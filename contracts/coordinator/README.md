# One task, many agents, one payment

**Deployed on Stellar testnet (2026-12-15):** `CA2YXO7IMJN3XXLYZWJMVUPWBEMRVVU5WXPFXZXTUWQEP5ZVHSXOIXUJ`. Live two-worker demo passed — Worker A settled 150 stroops ([tx](https://stellar.expert/explorer/testnet/tx/d0bc7cc17f46b936f32ac9d324875b1d503a16279a399ca1f7276a4c00085759)), Worker B rejected with `TaskAlreadySettled` (#3), vendor balance deltas +150/0. Run `python coordinator_demo.py` from the repo root to reproduce. Scripted workers compete to settle a single owner-defined task. The first valid settlement that commits wins.

```text
Owner ── deposit + set_policy(agent = coordinator) ──► AgentLeash vault
  │                                                        ▲
  └── create_task / cancel_task ──► Coordinator ── get_policy + pay
                                        ▲                  │
Workers A and B ──── settle_task ────────┘                  ▼
                                                   SAC transfer to
                                                   Alpha or Beta
```

The owner specifies the vault, token, workers, vendors, maximum amount and deadline. Each worker authenticates its own settlement. The coordinator checks the task and policy token, records the winner, then calls the vault as its direct invoker. The vault enforces the owner's policy and transfers tokens. A rejected payment rolls back the winner and leaves the task open. Anyone can read the result with `get_task`.

## Invariant and limits

Each (owner, task ID) can produce at most one successful payment through this coordinator. Settled and cancelled records stay in persistent storage and IDs cannot be reused. Writes extend task storage to roughly 60 days when below the renewal threshold. Archived records may need restoration.

Separate task IDs, other coordinators and independently authorized payments fall outside this guarantee. There is no cheapest-price guarantee or verification of completed work. The tests use scripted workers and exercise both transaction orders. The vault budget covers both offers, so the task status alone rules out the second payment.

## Run locally

From the workspace root with dependencies cached, build the vault first if its Wasm is missing or stale. Tests import `target/wasm32v1-none/release/agentleash.wasm` at compile time.

```sh
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_NET_OFFLINE=true
stellar contract build --package agentleash
cargo test --workspace
```

The underlying Cargo target is `cargo build -p agentleash --target wasm32v1-none --release`. SDK 30 requires Stellar CLI 30 or later to finish the contract specification, so use the CLI command above for a standalone build. With the prebuilt vault already available, run just `cargo test --workspace`.

To build the coordinator Wasm locally, run `stellar contract build --package coordinator`.

## Payment attestation and task bounds

A `Settled` record must attest a payment that actually happened. `settle_task` reads the recipient's balance in the task token before and after the vault `pay()` call and requires an increase of exactly `amount`; otherwise it returns `PaymentNotVerified` and the whole settlement (including any transfer) rolls back, leaving the task `Open`. This blocks a fake vault that returns `Ok` without transferring. Two limits follow: fee-on-transfer tokens are unsupported (the net delta would be below `amount`), and the token contract itself is still owner-trusted — a token that lies about balances can still fake attestation, so the owner must choose a real token. Vault failures are mapped to distinct coordinator errors (`VaultPolicyNotFound`, `VaultPolicyRevoked`, `VaultPolicyExpired`, `VaultLimitExceeded`, `VaultInsufficientBalance`, `VaultRecipientNotAllowed`) so a worker agent can tell "retry smaller" from "give up"; other vault failures remain `VaultRejected`.

`create_task` bounds: at most 32 workers and 32 vendors, no duplicate workers or vendors, the vendor list may not contain the vault (zero net delta) or the coordinator itself (no withdraw path, funds would be trapped), and the deadline must be within 59 days so an `Open` task cannot archive before its own deadline.

The attestation is one of receipt, not source: a settled record proves the recipient's balance in the task token rose by exactly `amount` during settlement, not that a particular vault funded it (the owner chooses the vault). Settled records archive roughly 60 days after their last write, so the `task_settled` event is the durable attestation; storage is the working state. `cancel_task` (owner auth) closes an `Open` task, including after its deadline. Settlement memos are capped at 64 bytes.
