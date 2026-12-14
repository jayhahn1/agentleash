#!/usr/bin/env python3
"""Live testnet demo: one task, many agents, one payment.

Owner funds the AgentLeash vault and sets a policy whose agent is the
coordinator contract. Two scripted workers race to settle the same task to
different vendors. Exactly one settlement succeeds; the second is rejected
with TaskAlreadySettled, and only the winning vendor's balance rises.

Testnet only. Owner secret is read from the burner wallet file and never
printed. Worker/vendor accounts are throwaway testnet accounts funded by
the owner with 5 XLM each (testnet stroops, no real money).
"""
import sys
import time

from stellar_sdk import Asset, Keypair, Network, SorobanServer, TransactionBuilder, scval, xdr
from stellar_sdk.contract import ContractClient
from stellar_sdk.contract.exceptions import SimulationFailedError
from stellar_sdk.soroban_rpc import GetTransactionStatus, SendTransactionStatus

RPC_URL = "https://soroban-testnet.stellar.org"
PASSPHRASE = Network.TESTNET_NETWORK_PASSPHRASE
VAULT_ID = open("contract_id.txt").read().strip()
COORD_ID = open("coordinator_id.txt").read().strip()
WALLET_PATH = "/home/hatch/workspace/crypto/stellar-burner/wallet.txt"
DEPOSIT = 1000        # stroops into the vault
TASK_MAX = 200        # stroops, task cap
SETTLE_AMOUNT = 150   # stroops, winning settlement
server = SorobanServer(RPC_URL)


def load_owner() -> Keypair:
    for line in open(WALLET_PATH):
        line = line.strip()
        if line.startswith("secret_key="):
            return Keypair.from_secret(line.split("=", 1)[1])
    raise RuntimeError("secret_key not found")


def step(title):
    print("\n" + "=" * 72 + f"\n{title}\n" + "=" * 72)


def client(cid):
    return ContractClient(cid, RPC_URL, PASSPHRASE)


def read(cid, fn, params, source):
    tx = client(cid).invoke(fn, parameters=params, source=source, restore=False)
    return scval.to_native(tx.result())


def write(cid, fn, params, signer):
    tx = client(cid).invoke(fn, parameters=params, source=signer.public_key, signer=signer)
    value = scval.to_native(tx.sign_and_submit())
    receipt = tx.get_transaction_response
    if receipt is None or receipt.status != GetTransactionStatus.SUCCESS:
        raise RuntimeError(f"{fn} has no successful receipt")
    print(f"    {fn} confirmed, ledger {receipt.ledger}")
    print(f"    https://stellar.expert/explorer/testnet/tx/{receipt.transaction_hash}")
    return value, receipt


def wait_for_tx(tx_hash, timeout=60):
    deadline = time.time() + timeout
    while time.time() < deadline:
        resp = server.get_transaction(tx_hash)
        if resp.status != GetTransactionStatus.NOT_FOUND:
            return resp
        time.sleep(2)
    raise TimeoutError(tx_hash)


def fund_accounts(owner, accounts):
    account = server.load_account(owner.public_key)
    builder = TransactionBuilder(account, PASSPHRASE, base_fee=1000)
    for kp in accounts:
        builder.append_create_account_op(destination=kp.public_key, starting_balance="5")
    tx = builder.set_timeout(120).build()
    tx.sign(owner)
    send = server.send_transaction(tx)
    if send.status == SendTransactionStatus.ERROR:
        raise RuntimeError(f"funding failed: {send.error_result_xdr}")
    result = wait_for_tx(send.hash)
    if result.status != GetTransactionStatus.SUCCESS:
        raise RuntimeError(f"funding tx failed: {result.result_xdr}")
    print(f"    funded {len(accounts)} throwaway accounts, tx {send.hash}")


def build_policy(token, expires_at):
    fields = {
        "token": scval.to_address(token),
        "per_tx_limit": scval.to_int128(500),
        "period_limit": scval.to_int128(500),
        "period_secs": scval.to_uint64(86400),
        "expires_at": scval.to_uint64(expires_at),
        "allowlist_enabled": scval.to_bool(False),
        "active": scval.to_bool(True),
    }
    return scval.to_map({scval.to_symbol(k): fields[k] for k in sorted(fields)})


def main() -> int:
    owner = load_owner()
    O = owner.public_key
    worker_a, worker_b = Keypair.random(), Keypair.random()
    vendor_a, vendor_b = Keypair.random(), Keypair.random()
    token = Asset.native().contract_id(PASSPHRASE)
    task_id = int(time.time())
    print(f"vault:       {VAULT_ID}")
    print(f"coordinator: {COORD_ID}")
    print(f"owner:       {O}")
    print(f"task_id:     {task_id}")

    step("Step 1 - Fund throwaway worker/vendor accounts (testnet)")
    fund_accounts(owner, [worker_a, worker_b, vendor_a, vendor_b])

    step(f"Step 2 - Owner deposits {DEPOSIT} stroops into the vault")
    bal, _ = write(VAULT_ID, "deposit",
                   [scval.to_address(O), scval.to_address(token), scval.to_int128(DEPOSIT)], owner)
    print(f"    vault balance for owner: {bal}")

    step("Step 3 - Owner sets policy: agent = coordinator contract")
    expires = int(time.time()) + 30 * 86400
    write(VAULT_ID, "set_policy",
          [scval.to_address(O), scval.to_address(COORD_ID), build_policy(token, expires)], owner)

    step("Step 4 - Owner creates one task for two competing workers")
    write(COORD_ID, "create_task", [
        scval.to_address(O), scval.to_uint64(task_id),
        scval.to_address(VAULT_ID), scval.to_address(token),
        scval.to_vec([scval.to_address(worker_a.public_key), scval.to_address(worker_b.public_key)]),
        scval.to_vec([scval.to_address(vendor_a.public_key), scval.to_address(vendor_b.public_key)]),
        scval.to_int128(TASK_MAX), scval.to_uint64(int(time.time()) + 3600),
    ], owner)

    va_before = read(token, "balance", [scval.to_address(vendor_a.public_key)], O)
    vb_before = read(token, "balance", [scval.to_address(vendor_b.public_key)], O)

    step(f"Step 5 - Worker A settles first: {SETTLE_AMOUNT} stroops to Vendor Alpha")
    _, receipt = write(COORD_ID, "settle_task", [
        scval.to_address(worker_a.public_key), scval.to_address(O),
        scval.to_uint64(task_id), scval.to_address(vendor_a.public_key),
        scval.to_int128(SETTLE_AMOUNT), scval.to_string("api-credits task"),
    ], worker_a)
    settle_tx = receipt.transaction_hash

    step("Step 6 - Worker B tries to settle the same task (must be rejected)")
    try:
        client(COORD_ID).invoke("settle_task", parameters=[
            scval.to_address(worker_b.public_key), scval.to_address(O),
            scval.to_uint64(task_id), scval.to_address(vendor_b.public_key),
            scval.to_int128(SETTLE_AMOUNT), scval.to_string("api-credits task"),
        ], source=worker_b.public_key, restore=False)
        print("    ERROR: second settlement was NOT rejected")
        return 1
    except SimulationFailedError as e:
        msg = str(e)
        print(f"    rejected as expected: {msg[:300]}")
        assert "Error(Contract, #3)" in msg or "TaskAlreadySettled" in msg, msg

    step("Step 7 - Verify exactly one payment")
    task = read(COORD_ID, "get_task", [scval.to_address(O), scval.to_uint64(task_id)], O)
    print(f"    task: {task}")
    va_after = read(token, "balance", [scval.to_address(vendor_a.public_key)], O)
    vb_after = read(token, "balance", [scval.to_address(vendor_b.public_key)], O)
    print(f"    Vendor Alpha delta: {va_after - va_before} stroops (expect {SETTLE_AMOUNT})")
    print(f"    Vendor Beta  delta: {vb_after - vb_before} stroops (expect 0)")
    assert va_after - va_before == SETTLE_AMOUNT
    assert vb_after - vb_before == 0
    print("\nDEMO PASSED: one task, two agents, exactly one payment.")
    print(f"settlement tx: https://stellar.expert/explorer/testnet/tx/{settle_tx}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
