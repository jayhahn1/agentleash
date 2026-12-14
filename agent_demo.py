#!/usr/bin/env python3
"""Buy simulated API credits and verify spending controls on Stellar testnet."""

import os
import re
import sys
import time
from dataclasses import dataclass

from stellar_sdk import Asset, Keypair, Network, SorobanServer, StrKey, TransactionBuilder, scval, xdr
from stellar_sdk.contract import ContractClient
from stellar_sdk.contract.exceptions import SimulationFailedError
from stellar_sdk.soroban_rpc import GetTransactionResponse, GetTransactionStatus, SendTransactionStatus

# ---------------------------------------------------------------------------
# Configuration
# ---------------------------------------------------------------------------
RPC_URL = "https://soroban-testnet.stellar.org"
PASSPHRASE = Network.TESTNET_NETWORK_PASSPHRASE  # "Test SDF Network ; September 2015"

def _load_contract_id() -> str:
    try:
        with open("contract_id.txt") as f:
            cid = f.read().strip()
            if cid.startswith("C"):
                return cid
    except OSError:
        pass
    return "CDSCDJYZQ3RKKLZS274VCGHK4ATFQ2MQYTVOQCC7PFHIZ2LTZUEAHUS2"

LEASH_ID = _load_contract_id()
EXPECTED_OWNER = "GCFU7G2YY7JH5JU2ZOYF7A3LO4V23GU5GEO4QKIXMTS3ZQ6FOWQPH3Z2"
DEPOSIT_AMOUNT = 1000          # stroops (0.0001 XLM)
PER_TX_LIMIT = 100
PERIOD_LIMIT = 250
PERIOD_SECS = 86400            # 1 day
POLICY_TTL_SECS = 30 * 86400   # policy expires 30 days from now
NEW_ACCOUNT_XLM = "5"          # starting balance for agent / recipient accounts
server = SorobanServer(RPC_URL)


# ---------------------------------------------------------------------------
# Generic helpers
# ---------------------------------------------------------------------------

def step(title: str) -> None:
    print("\n" + "=" * 72)
    print(title)
    print("=" * 72)


def show_confirmation(action: str, receipt: GetTransactionResponse) -> None:
    print(f"    Confirmed on testnet ({action}, ledger {receipt.ledger})")
    print(f"    https://stellar.expert/explorer/testnet/tx/{receipt.transaction_hash}")


def wait_for_tx(tx_hash: str, timeout: int = 60):
    """Poll the RPC until a transaction leaves NOT_FOUND state."""
    deadline = time.time() + timeout
    while time.time() < deadline:
        resp = server.get_transaction(tx_hash)
        if resp.status != GetTransactionStatus.NOT_FOUND:
            return resp
        time.sleep(2)
    raise TimeoutError(f"transaction {tx_hash} not confirmed after {timeout}s")


def submit_setup(tx_envelope) -> None:
    """Send the signed account creation transaction via RPC and wait."""
    send = server.send_transaction(tx_envelope)
    if send.status == SendTransactionStatus.ERROR:
        raise RuntimeError(f"sendTransaction error: {send.error_result_xdr}")
    result = wait_for_tx(send.hash)
    if result.status != GetTransactionStatus.SUCCESS:
        raise RuntimeError(f"transaction {send.hash} failed: {result.result_xdr}")
    show_confirmation("Create testnet demo accounts", result)


def client(contract_id: str) -> ContractClient:
    return ContractClient(contract_id, RPC_URL, PASSPHRASE)


def read(contract_id: str, fn: str, params, source: str):
    """Read-only call: simulate and return the decoded result."""
    tx = client(contract_id).invoke(fn, parameters=params, source=source, restore=False)
    return scval.to_native(tx.result())


def write(contract_id: str, fn: str, params, signer: Keypair):
    """State-changing call: simulate, sign as source account, submit, decode result."""
    tx = client(contract_id).invoke(
        fn, parameters=params, source=signer.public_key, signer=signer
    )
    value = scval.to_native(tx.sign_and_submit())
    receipt = tx.get_transaction_response
    if receipt is None or receipt.status != GetTransactionStatus.SUCCESS:
        raise RuntimeError(f"{fn} has no successful testnet receipt")
    show_confirmation(fn, receipt)
    return value, receipt


def ledger_timestamp() -> int:
    """Latest ledger close time (seconds). Falls back to wall clock."""
    try:
        latest = server.get_latest_ledger()
        resp = server.get_ledgers(start_ledger=latest.sequence, limit=1)
        return int(resp.ledgers[0].ledger_close_time)
    except Exception as e:
        print(f"    (could not read ledger close time: {e}; using wall clock)")
        return int(time.time())


# ---------------------------------------------------------------------------
# Token resolution
# ---------------------------------------------------------------------------

def resolve_token(owner: Keypair) -> str:
    sac_id = Asset.native().contract_id(PASSPHRASE)
    symbol = read(sac_id, "symbol", [], owner.public_key)
    print(f"    Testnet native XLM SAC: {sac_id} (symbol = {symbol!r})")
    return sac_id


def token_balance(token: str, who: str, source: str) -> int:
    return read(token, "balance", [scval.to_address(who)], source)


# ---------------------------------------------------------------------------
# Policy struct encoding
# ---------------------------------------------------------------------------

def build_policy(token: str, expires_at: int) -> xdr.SCVal:
    """
    A #[contracttype] struct is encoded as an ScMap whose keys are ScSymbols
    of the field names, and the host REQUIRES those keys to be sorted
    (byte order). We build the map explicitly in sorted order with
    scval.to_symbol + scval.to_map so the encoding does not depend on how a
    helper orders dict keys.
    """
    fields = {
        "token": scval.to_address(token),
        "per_tx_limit": scval.to_int128(PER_TX_LIMIT),
        "period_limit": scval.to_int128(PERIOD_LIMIT),
        "period_secs": scval.to_uint64(PERIOD_SECS),
        "expires_at": scval.to_uint64(expires_at),
        "allowlist_enabled": scval.to_bool(False),
        "active": scval.to_bool(True),
    }
    # Sorted order: active, allowlist_enabled, expires_at, per_tx_limit,
    #               period_limit, period_secs, token
    return scval.to_map({scval.to_symbol(k): fields[k] for k in sorted(fields)})


def simulate_denial(params: list[xdr.SCVal], source: str, code: int, name: str) -> None:
    """Check the specific contract rejection without signing or submitting."""
    try:
        client(LEASH_ID).invoke("pay", parameters=params, source=source, restore=False)
    except SimulationFailedError as exc:
        match = re.search(r"Error\(Contract, #(\d+)\)", str(exc))
        if match is None or int(match.group(1)) != code:
            raise
        print(f"    Testnet RPC simulation denied pay with {name} (#{code}); no transaction submitted")
    else:
        raise RuntimeError(f"Expected {name} (#{code}), but the payment simulation succeeded")


@dataclass(frozen=True)
class PaymentState:
    vault: int
    recipient: int
    spent: int


def verify_delta(before: PaymentState, after: PaymentState, paid: int, spent: int) -> None:
    expected = PaymentState(before.vault - paid, before.recipient + paid, before.spent + spent)
    if after != expected:
        raise RuntimeError(f"Unexpected testnet state: expected {expected}, observed {after}")


@dataclass(frozen=True)
class CreditQuote:
    recipient: str
    asset: str
    amount: int
    credits: int


def confirmed_events(receipt: GetTransactionResponse) -> list[xdr.ContractEvent]:
    if receipt.status != GetTransactionStatus.SUCCESS or not receipt.result_meta_xdr:
        raise RuntimeError("Demo vendor requires successful testnet transaction metadata")
    meta = xdr.TransactionMeta.from_xdr(receipt.result_meta_xdr)
    if meta.v4 is not None:
        return [event for operation in meta.v4.operations for event in operation.events]
    if meta.v3 is not None and meta.v3.soroban_meta is not None:
        return meta.v3.soroban_meta.events
    raise RuntimeError("Demo vendor found no supported Soroban transaction metadata")


class DemoVendor:
    """In-process fixture with simulated credits and no service or API calls."""

    def __init__(self, recipient: str, asset: str):
        self.recipient = recipient
        self.asset = asset
        self.credits = 0
        self.redeemed: set[str] = set()
        print("    Demo vendor fixture (in-process only; API credits are simulated)")

    def quote(self, credits: int, amount: int) -> CreditQuote:
        return CreditQuote(self.recipient, self.asset, amount, credits)

    def issue(self, quote: CreditQuote, receipt: GetTransactionResponse) -> None:
        if receipt.transaction_hash in self.redeemed:
            raise RuntimeError("Demo vendor already redeemed this transaction")
        if (quote.recipient, quote.asset) != (self.recipient, self.asset):
            raise RuntimeError("Quote does not belong to this demo vendor")

        asset = StrKey.decode_contract(quote.asset)
        topics = [
            scval.to_symbol("transfer"),
            scval.to_address(LEASH_ID),
            scval.to_address(quote.recipient),
        ]
        for event in confirmed_events(receipt):
            body = event.body.v0
            if (
                event.type == xdr.ContractEventType.CONTRACT
                and event.contract_id is not None
                and event.contract_id.contract_id.hash == asset
                and body is not None
                and body.topics[:3] == topics
                and body.data == scval.to_int128(quote.amount)
            ):
                self.redeemed.add(receipt.transaction_hash)
                self.credits += quote.credits
                print(
                    f"    Demo vendor fixture verified the testnet XLM transfer and issued "
                    f"{quote.credits} simulated API credits (total: {self.credits})"
                )
                return
        raise RuntimeError("Confirmed transaction has no vault transfer matching the quote")


# ---------------------------------------------------------------------------
# Main story
# ---------------------------------------------------------------------------

def main() -> int:
    secret = os.environ.get("AGENTLEASH_OWNER_SECRET")
    if not secret:
        print("ERROR: set AGENTLEASH_OWNER_SECRET to the deployer secret key (testnet).")
        return 1
    owner = Keypair.from_secret(secret)
    if owner.public_key != EXPECTED_OWNER:
        print(f"WARNING: owner {owner.public_key} is not the expected deployer {EXPECTED_OWNER}")
    agent = Keypair.random()
    recipient = Keypair.random()
    O, A, R = owner.public_key, agent.public_key, recipient.public_key
    # Step 0: sanity
    step("Step 0 - Contract sanity check")
    print(f"    AgentLeash contract: {LEASH_ID}")
    print(f"    version() = {read(LEASH_ID, 'version', [], O)}")
    # Step 1: token
    step("Step 1 - Resolve token (native XLM Stellar Asset Contract)")
    token = resolve_token(owner)
    # Abort before funding anything if the contract was never initialized.
    # version() returns a constant and get_balance() returns 0 even on an
    # uninitialized instance (neither calls require_init), so neither proves
    # init happened. Probe by simulating init(owner) instead, without
    # signing or submitting: on an initialized instance simulation fails
    # with AlreadyInitialized (#14); on an uninitialized instance it
    # succeeds, which means we must abort before funding any accounts.
    try:
        client(LEASH_ID).invoke(
            "init", parameters=[scval.to_address(O)], source=O, restore=False
        )
    except SimulationFailedError as exc:
        match = re.search(r"Error\(Contract, #(\d+)\)", str(exc))
        if match is None or int(match.group(1)) != 14:
            print(f"ERROR: init probe failed unexpectedly: {exc}; aborting before funding any accounts.")
            return 1
        print("    init probe: AlreadyInitialized (#14) as expected; contract is initialized")
    else:
        print("ERROR: contract is not initialized (simulated init succeeded). Run init first; aborting before funding any accounts.")
        return 1
    # Step 2: actors
    step("Step 2 - Actors")
    print(f"    Owner     : {O}")
    print(f"    Agent     : {A}   (fresh, secret kept in memory only)")
    print(f"    Recipient : {R}   (fresh)")
    print(f"    Creating agent + recipient accounts with {NEW_ACCOUNT_XLM} XLM each ...")
    acct = server.load_account(O)
    tx = (
        TransactionBuilder(acct, PASSPHRASE, base_fee=100)
        .append_create_account_op(destination=A, starting_balance=NEW_ACCOUNT_XLM)
        .append_create_account_op(destination=R, starting_balance=NEW_ACCOUNT_XLM)
        .set_timeout(300)
        .build()
    )
    tx.sign(owner)
    submit_setup(tx)
    # Step 3: deposit
    step(f"Step 3 - Owner deposits {DEPOSIT_AMOUNT} stroops into the vault")
    new_bal, _ = write(
        LEASH_ID, "deposit",
        [scval.to_address(O), scval.to_address(token), scval.to_int128(DEPOSIT_AMOUNT)],
        owner,
    )
    print(f"    deposit() returned new vault balance: {new_bal}")
    # Step 4: policy
    step("Step 4 - Owner sets agent policy")
    now = ledger_timestamp()
    expires_at = now + POLICY_TTL_SECS
    print(f"    policy expires at Unix timestamp {expires_at}")
    owner_agent = [scval.to_address(O), scval.to_address(A)]
    try:
        write(
            LEASH_ID, "set_policy",
            [scval.to_address(O), scval.to_address(A), build_policy(token, expires_at)],
            owner,
        )
        print(f"    get_policy() = {read(LEASH_ID, 'get_policy', [scval.to_address(O), scval.to_address(A)], O)}")
        vendor = DemoVendor(R, token)
        small = vendor.quote(credits=10, amount=50)
        large = vendor.quote(credits=40, amount=200)
        def snapshot(label: str) -> PaymentState:
            state = PaymentState(
                vault=read(LEASH_ID, "get_balance", [scval.to_address(O), scval.to_address(token)], O),
                recipient=token_balance(token, R, O),
                spent=read(LEASH_ID, "get_spent", owner_agent, O)["spent"],
            )
            print(
                f"    Testnet ledger read via RPC simulation ({label}, in stroops): "
                f"vault={state.vault}, vendor={state.recipient}, autonomous spent={state.spent}"
            )
            return state
        def payment_args(quote: CreditQuote) -> list[xdr.SCVal]:
            return [
                scval.to_address(A), scval.to_address(O), scval.to_address(quote.recipient),
                scval.to_int128(quote.amount), scval.to_string(f"demo API credits: {quote.credits}"),
            ]
        step(f"Step 5 - Agent buys {small.credits} demo API credits for {small.amount} stroops")
        before = snapshot("before autonomous purchase")
        _, receipt = write(LEASH_ID, "pay", payment_args(small), agent)
        after = snapshot("after autonomous purchase")
        verify_delta(before, after, small.amount, small.amount)
        vendor.issue(small, receipt)
        step(f"Step 6 - Agent tries {large.amount} stroops against the {PER_TX_LIMIT}-stroop cap")
        before = snapshot("before over-limit attempt")
        simulate_denial(payment_args(large), A, 7, "ExceedsPerTx")
        after = snapshot("after over-limit attempt")
        verify_delta(before, after, 0, 0)
        print("    Verified: vault and vendor balances unchanged")
        step(f"Step 7 - Agent requests owner approval for {large.credits} demo API credits")
        request_id, _ = write(LEASH_ID, "request_approval", payment_args(large), agent)
        print(f"    Request #{request_id}; demo credits issued so far: {vendor.credits}")
        before = snapshot("before owner approval")
        step(f"Step 8 - Owner approves request #{request_id} for {large.amount} stroops")
        _, receipt = write(
            LEASH_ID, "approve_request", [scval.to_address(O), scval.to_uint64(request_id)], owner
        )
        after = snapshot("after owner approval")
        verify_delta(before, after, large.amount, 0)
        print("    Verified: the vault paid the vendor and autonomous spent stayed flat")
        vendor.issue(large, receipt)
        step(f"Step 9 - Owner revokes the agent; retry the {small.amount}-stroop purchase")
        if read(LEASH_ID, "remaining", owner_agent, O) < small.amount:
            raise RuntimeError("The retry must be within the active policy's remaining budget")
        write(LEASH_ID, "revoke", owner_agent, owner)
    except (Exception, KeyboardInterrupt):
        try:
            write(LEASH_ID, "revoke", owner_agent, owner)
        except (Exception, KeyboardInterrupt) as cleanup_error:
            print(f"    Cleanup revocation could not be confirmed: {cleanup_error}", file=sys.stderr)
        else:
            print("    Cleanup revocation confirmed on testnet.", file=sys.stderr)
        raise
    before = snapshot("before revoked agent's attempt")
    simulate_denial(payment_args(small), A, 3, "PolicyRevoked")
    after = snapshot("after revoked agent's attempt")
    verify_delta(before, after, 0, 0)
    print(f"\nDemo complete. Demo vendor fixture issued {vendor.credits} simulated API credits.")
    return 0

if __name__ == "__main__":
    sys.exit(main())
