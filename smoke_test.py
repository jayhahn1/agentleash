"""Smoke test AgentLeash on testnet: version() + init().

Reads the burner secret key from wallet.txt (never printed).
Prints the contract version and the init transaction result.
"""
import sys

from stellar_sdk import Keypair, SorobanServer, scval
from stellar_sdk.contract import ContractClient

RPC_URL = "https://soroban-testnet.stellar.org"
NETWORK_PASSPHRASE = "Test SDF Network ; September 2015"
WALLET_PATH = "/home/hatch/workspace/crypto/stellar-burner/wallet.txt"
CONTRACT_ID_PATH = "/home/hatch/workspace/crypto/agentleash/contract_id.txt"


def load_secret() -> str:
    for line in open(WALLET_PATH):
        line = line.strip()
        if line.startswith("secret_key="):
            return line.split("=", 1)[1]
    raise RuntimeError("secret_key not found")


def main() -> int:
    secret = load_secret()
    kp = Keypair.from_secret(secret)
    contract_id = open(CONTRACT_ID_PATH).read().strip()
    print("contract_id:", contract_id)

    client = ContractClient(
        contract_id=contract_id,
        rpc_url=RPC_URL,
        network_passphrase=NETWORK_PASSPHRASE,
    )

    # version() -> u32 (read-only: simulate, no submit)
    v = client.invoke(
        "version",
        source=kp.public_key,
        signer=kp,
        parse_result_xdr_fn=lambda v: scval.from_uint32(v),
    ).simulate()
    print("version result:", v.result())

    # init(admin=deployer) — one-time; AlreadyInitialized (#14) means it
    # was already initialized in a previous run, which is fine.
    try:
        r = client.invoke(
            "init",
            parameters=[scval.to_address(kp.public_key)],
            source=kp.public_key,
            signer=kp,
        ).sign_and_submit()
        print("init result:", r)
        print("init tx status: OK (initialized now)")
    except Exception as e:
        if "#14" in str(e) or "AlreadyInitialized" in str(e):
            print("init tx status: OK (already initialized in a previous run)")
        else:
            raise
    return 0


if __name__ == "__main__":
    sys.exit(main())
