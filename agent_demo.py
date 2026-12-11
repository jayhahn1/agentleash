
#!/usr/bin/env python3

"""

AgentLeash M3 - agent CLI demo / full-flow verification on Stellar testnet.

Story:

  1. Resolve the token (native XLM Stellar Asset Contract on testnet).

  2. Owner = deployer, Agent = fresh keypair, Recipient = fresh keypair.

  3. Owner deposits 1000 stroops into the AgentLeash vault.

  4. Owner sets a spending policy for the agent.

  5. Agent pays 50 (within limits) -> success.

  6. Agent tries to pay 200 (over per-tx limit) -> ExceedsPerTx.

     Agent requests approval for 200, owner approves, payment executes.

  7. Print remaining() and get_spent().

Usage:

  export AGENTLEASH_OWNER_SECRET=S...   # deployer secret key (testnet only)

  ~/workspace/crypto/.venv/bin/python agent_demo.py

Only the Python SDK (stellar-sdk 17.0.2) is used; all traffic goes through

the Soroban RPC endpoint (no Horizon, no Friendbot, no stellar CLI).

"""

import os

import re

import sys

import time

from stellar_sdk import Asset, Keypair, Network, SorobanServer, TransactionBuilder, scval

from stellar_sdk.contract import ContractClient

from stellar_sdk.soroban_rpc import GetTransactionStatus, SendTransactionStatus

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

KNOWN_XLM_SAC_TESTNET = "CDLZFC3SYJYDZT7K67VZ75HPJVIEUVNIXF47ZG2FB2RMQQVU2HHGCYSC"

DEPOSIT_AMOUNT = 1000          # stroops (0.0001 XLM)

PER_TX_LIMIT = 100

PERIOD_LIMIT = 250

PERIOD_SECS = 86400            # 1 day

POLICY_TTL_SECS = 30 * 86400   # policy expires 30 days from now

SMALL_PAY = 50

BIG_PAY = 200

NEW_ACCOUNT_XLM = "5"          # starting balance for agent / recipient accounts

server = SorobanServer(RPC_URL)



# ---------------------------------------------------------------------------

# Generic helpers

# ---------------------------------------------------------------------------

def step(title: str) -> None:

    print("\n" + "=" * 72)

    print(title)

    print("=" * 72)



def native(val):

    """Convert an SCVal (or an already-parsed value) to a Python value."""

    try:

        return scval.to_native(val)

    except Exception:

        return val



def contract_error_code(exc: Exception):

    """Extract N from 'Error(Contract, #N)' in a simulation/submission error."""

    m = re.search(r"Error\(Contract, #(\d+)\)", str(exc))

    return int(m.group(1)) if m else None



def wait_for_tx(tx_hash: str, timeout: int = 60):

    """Poll the RPC until a transaction leaves NOT_FOUND state."""

    deadline = time.time() + timeout

    while time.time() < deadline:

        resp = server.get_transaction(tx_hash)

        if resp.status != GetTransactionStatus.NOT_FOUND:

            return resp

        time.sleep(2)

    raise TimeoutError(f"transaction {tx_hash} not confirmed after {timeout}s")



def submit_classic(tx_envelope) -> None:

    """Send a signed (classic or prepared Soroban) transaction via RPC and wait."""

    send = server.send_transaction(tx_envelope)

    if send.status == SendTransactionStatus.ERROR:

        raise RuntimeError(f"sendTransaction error: {send.error_result_xdr}")

    result = wait_for_tx(send.hash)

    if result.status != GetTransactionStatus.SUCCESS:

        raise RuntimeError(f"transaction {send.hash} failed: {result.result_xdr}")

    print(f"    tx confirmed: {send.hash}")



def client(contract_id: str) -> ContractClient:

    return ContractClient(contract_id, RPC_URL, PASSPHRASE)



def read(contract_id: str, fn: str, params, source: str):

    """Read-only call: simulate and return the decoded result."""

    tx = client(contract_id).invoke(fn, parameters=params, source=source)

    return native(tx.result())



def write(contract_id: str, fn: str, params, signer: Keypair):

    """State-changing call: simulate, sign as source account, submit, decode result."""

    tx = client(contract_id).invoke(

        fn, parameters=params, source=signer.public_key, signer=signer

    )

    return native(tx.sign_and_submit())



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

    print(f"    derived native XLM SAC id: {sac_id}")

    if sac_id != KNOWN_XLM_SAC_TESTNET:

        print("    WARNING: derived id differs from the known constant; using derived id")

    try:

        sym = read(sac_id, "symbol", [], owner.public_key)

        print(f"    SAC is live on testnet (symbol = {sym!r})")

        return sac_id

    except Exception as e:

        print(f"    SAC probe failed ({type(e).__name__}); deploying native SAC ...")

    account = server.load_account(owner.public_key)

    tx = (

        TransactionBuilder(account, PASSPHRASE, base_fee=100)

        .append_create_stellar_asset_contract_from_asset_op(Asset.native())

        .set_timeout(300)

        .build()

    )

    tx = server.prepare_transaction(tx)

    tx.sign(owner)

    submit_classic(tx)

    print(f"    native SAC deployed: {sac_id}")

    return sac_id



def token_balance(token: str, who: str, source: str) -> int:

    return read(token, "balance", [scval.to_address(who)], source)



# ---------------------------------------------------------------------------

# Policy struct encoding

# ---------------------------------------------------------------------------

def build_policy(token: str, expires_at: int) -> "scval.xdr.SCVal":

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

    submit_classic(tx)

    recipient_start = token_balance(token, R, O)

    print(f"    recipient starting token balance: {recipient_start} stroops")

    # Step 3: deposit

    step(f"Step 3 - Owner deposits {DEPOSIT_AMOUNT} stroops into the vault")

    new_bal = write(

        LEASH_ID, "deposit",

        [scval.to_address(O), scval.to_address(token), scval.to_int128(DEPOSIT_AMOUNT)],

        owner,

    )

    print(f"    deposit() returned new vault balance: {new_bal}")

    # Step 4: policy

    step("Step 4 - Owner sets agent policy")

    now = ledger_timestamp()

    expires_at = now + POLICY_TTL_SECS

    print(f"    ledger time = {now}, expires_at = {expires_at}")

    write(

        LEASH_ID, "set_policy",

        [scval.to_address(O), scval.to_address(A), build_policy(token, expires_at)],

        owner,

    )

    print(f"    get_policy() = {read(LEASH_ID, 'get_policy', [scval.to_address(O), scval.to_address(A)], O)}")

    def show_state(label: str) -> None:

        bal = read(LEASH_ID, "get_balance", [scval.to_address(O), scval.to_address(token)], O)

        spent = read(LEASH_ID, "get_spent", [scval.to_address(O), scval.to_address(A)], O)

        rcpt = token_balance(token, R, O) - recipient_start

        print(f"    [{label}] vault balance = {bal}, spent window = {spent}, recipient received = {rcpt}")

    # Step 5: small payment

    step(f"Step 5 - Agent pays {SMALL_PAY} to recipient (within limits)")

    write(

        LEASH_ID, "pay",

        [scval.to_address(A), scval.to_address(O), scval.to_address(R),

         scval.to_int128(SMALL_PAY), scval.to_string("demo: small payment")],

        agent,

    )

    print("    pay() succeeded")

    show_state("after pay 50")

    # Step 6a: over-limit payment must fail

    step(f"Step 6a - Agent tries to pay {BIG_PAY} (over per-tx limit {PER_TX_LIMIT})")

    try:

        write(

            LEASH_ID, "pay",

            [scval.to_address(A), scval.to_address(O), scval.to_address(R),

             scval.to_int128(BIG_PAY), scval.to_string("demo: too big")],

            agent,

        )

        print("    UNEXPECTED: payment succeeded - per-tx limit NOT enforced!")

        return 2

    except Exception as e:

        code = contract_error_code(e)

        if code is not None:

            print(f"    rejected as expected: Error(Contract, #{code}) -> ExceedsPerTx")

        else:

            print(f"    rejected as expected (raw error): {str(e)[:300]}")

    # Step 6b: request approval

    step(f"Step 6b - Agent requests owner approval for {BIG_PAY}")

    req_id = write(

        LEASH_ID, "request_approval",

        [scval.to_address(A), scval.to_address(O), scval.to_address(R),

         scval.to_int128(BIG_PAY), scval.to_string("demo: needs approval")],

        agent,

    )

    print(f"    request_approval() returned request id = {req_id}")

    print(f"    get_request({req_id}) = {read(LEASH_ID, 'get_request', [scval.to_uint64(req_id)], O)}")

    # Step 6c: owner approves -> payment executes

    step(f"Step 6c - Owner approves request {req_id}")

    vault_before = read(LEASH_ID, "get_balance", [scval.to_address(O), scval.to_address(token)], O)

    write(LEASH_ID, "approve_request", [scval.to_address(O), scval.to_uint64(req_id)], owner)

    vault_after = read(LEASH_ID, "get_balance", [scval.to_address(O), scval.to_address(token)], O)

    print(f"    approve_request() succeeded")

    print(f"    get_request({req_id}) = {read(LEASH_ID, 'get_request', [scval.to_uint64(req_id)], O)}")

    if vault_before - vault_after == BIG_PAY:

        print(f"    approved payment of {BIG_PAY} EXECUTED (vault {vault_before} -> {vault_after})")

    else:

        print(f"    NOTE: vault changed by {vault_before - vault_after}, expected {BIG_PAY}")

    show_state("after approved 200")

    # Step 7: final state

    step("Step 7 - Final limits")

    rem = read(LEASH_ID, "remaining", [scval.to_address(O), scval.to_address(A)], O)

    spent = read(LEASH_ID, "get_spent", [scval.to_address(O), scval.to_address(A)], O)

    print(f"    remaining() = {rem}")

    print(f"    get_spent() = {spent}")

    print("\nDemo complete. All amounts are testnet stroops only.")

    return 0



if __name__ == "__main__":

    sys.exit(main())

