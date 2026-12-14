#!/usr/bin/env python3
"""Deploy the AgentLeash coordinator contract to Stellar testnet.

Reads the burner secret from ~/workspace/crypto/stellar-burner/wallet.txt
(never printed). The coordinator has no init; the contract ID is written to
coordinator_id.txt only after creation succeeds. The vault contract is not
touched.
"""
import sys

from stellar_sdk import Keypair, SorobanServer
from stellar_sdk.contract import ContractClient

RPC_URL = "https://soroban-testnet.stellar.org"
NETWORK_PASSPHRASE = "Test SDF Network ; September 2015"
WASM_PATH = "/home/hatch/workspace/crypto/agentleash/target/wasm32v1-none/release/coordinator.wasm"
WALLET_PATH = "/home/hatch/workspace/crypto/stellar-burner/wallet.txt"
OUT_PATH = "/home/hatch/workspace/crypto/agentleash/coordinator_id.txt"


def load_secret() -> str:
    for line in open(WALLET_PATH):
        line = line.strip()
        if line.startswith("secret_key="):
            return line.split("=", 1)[1]
    raise RuntimeError("secret_key not found in wallet.txt")


def main() -> int:
    kp = Keypair.from_secret(load_secret())
    print("deployer:", kp.public_key)
    wasm = open(WASM_PATH, "rb").read()
    print("wasm bytes:", len(wasm))
    server = SorobanServer(RPC_URL)
    print("network:", server.get_network().passphrase)
    print("latest ledger:", server.get_latest_ledger().sequence)
    wasm_id = ContractClient.upload_contract_wasm(
        contract=wasm, source=kp.public_key, signer=kp,
        soroban_server=server, network_passphrase=NETWORK_PASSPHRASE,
    )
    print("wasm_id:", wasm_id.hex())
    contract_id = ContractClient.create_contract(
        wasm_id=wasm_id, source=kp.public_key, signer=kp,
        soroban_server=server, network_passphrase=NETWORK_PASSPHRASE,
    )
    print("coordinator_id:", contract_id)
    with open(OUT_PATH, "w") as f:
        f.write(contract_id + "\n")
    print("saved to", OUT_PATH)
    return 0


if __name__ == "__main__":
    sys.exit(main())
