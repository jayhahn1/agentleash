# AgentLeash

> **AgentLeash lets an AI agent pay within owner-set limits on Stellar.** For an exception, owner approval settles only the requested payment — to the recorded recipient, in the recorded asset and amount — without raising the agent's limits or using its autonomous budget. Revocation blocks new agent payments and approval requests; the owner can still approve or reject pending requests, which have no approval deadline.
>
> **Proof (testnet, 2026-12-12):** request #2 — owner approval paid the vendor 200 stroops, vault balance fell from 1,700 to 1,500, and autonomous spend stayed at 50. [Request tx](https://stellar.expert/explorer/testnet/tx/104ecd40d95bf4cf2d2bfe60e66458ed31522e3a6330216bfeee7c47fe5b9d6d) · [Approval tx](https://stellar.expert/explorer/testnet/tx/56683d61597d295f5a4964925c765b2366608df8804abc003f40158f160e858b)

![Network](https://img.shields.io/badge/network-Stellar%20testnet-blue)
![Protocol](https://img.shields.io/badge/protocol-30-blueviolet)
![soroban-sdk](https://img.shields.io/badge/soroban--sdk-30.0.0-orange)
![stellar-cli](https://img.shields.io/badge/stellar--cli-30.0.1-orange)
![Tests](https://img.shields.io/badge/tests-37%2F37%20passing-brightgreen)
![License](https://img.shields.io/badge/license-MIT-green)

Built for **Stellar Hacks: Full Orbit**.

---

## Table of Contents

1. [The Problem](#the-problem)
2. [How It Works](#how-it-works)
3. [Live on Testnet](#live-on-testnet)
4. [Quickstart](#quickstart)
5. [Verified Demo Run](#verified-demo-run)
6. [Contract API](#contract-api)
7. [Design Decisions and Known Limitations](#design-decisions-and-known-limitations)
8. [Project Layout](#project-layout)
9. [License](#license)

---

## The Problem

AI agents are increasingly asked to act on our behalf: buying API credits, paying for data, settling invoices, tipping services. To do that, they need to move money.

That leaves two bad options:

- **Give the agent a funded key.** If the agent is buggy, prompt-injected, or compromised, it can drain the entire balance.
- **Require a human signature for every payment.** This is safe, but the agent is no longer autonomous, which defeats the purpose.

What agents need is **bounded autonomy**: freedom to spend small amounts on their own, hard limits enforced by something they cannot override, and a human in the loop only when a payment goes beyond those limits.

### How AgentLeash Solves It

AgentLeash is a Soroban smart contract that acts as a **custodial vault with per-agent policies**:

- **The contract holds vault funds.** The agent asks the contract to pay, and the contract checks the policy on-chain. The demo agent receives a separate 5 testnet XLM balance for fees.
- **Hard limits are enforced by the contract.** These include a per-transaction cap, a rolling period cap, an expiry time, and an optional recipient allowlist.
- **Over-limit payments require a separate approval request.** The contract rejects the `pay` call. The agent can then call `request_approval`. The Owner can approve or reject the request, and an approval executes the payment atomically.
- **The Owner can revoke the agent's policy.** Revocation blocks new `pay` and `request_approval` calls under that policy. The Owner can still approve or reject existing pending requests.

### What Is Novel, and What Is Not

Spending caps and escalation to a human have precedents on Stellar, and we do not claim otherwise:

| Precedent | What it already documents |
|---|---|
| [Soroban SpendGuard (deegalabs)](https://github.com/deegalabs/stellar-402-spendguard) | A Soroban contract holding funds with daily and per-transaction caps, a merchant whitelist, and an emergency payment pause. |
| [SpendGuard proxy (nicofains1)](https://github.com/nicofains1/spendguard/blob/main/README.md) | An HTTP proxy that evaluates x402 payment requests before signing and routes above-threshold requests to an operator for approval. |

Our contribution is the **exception lifecycle inside the vault**: the agent records the exact payment terms (recipient, asset, amount) on-chain, and one owner approval both closes that request and transfers that exact payment — without raising the agent's limits or consuming its autonomous budget. The proof line at the top of this README is that lifecycle settling on testnet.

On top of the vault we built a **multi-agent task coordinator** (below): several worker agents compete to settle one owner-defined task, and Soroban guarantees exactly one payment. The coordinator needs no vault change — a policy is keyed by (owner, agent), so the coordinator contract itself becomes the agent.

---

## How It Works

### Roles

| Role | What it does |
|---|---|
| **Owner** | Initializes the vault, deposits and withdraws funds, sets and revokes agent policies, manages recipient allowlists, and approves or rejects requests. |
| **Agent** | An address (for example, a key held by an AI agent) that can call `pay` within its policy, or call `request_approval` for amounts beyond it. |
| **Recipient** | Any address receiving a payment. If the allowlist is enabled, it must be explicitly allowed for that agent. |

### Flow

```text
                 deposit / withdraw
   ┌─────────┐  set_policy / revoke   ┌──────────────────────────────┐
   │  OWNER  │ ─────────────────────▶ │       AgentLeash Vault       │
   └─────────┘  approve / reject      │  (Soroban contract, holds    │
        ▲                             │   the tokens)                │
        │ approval request            │                              │
        │ (req_new event)             │  Policy per agent:           │
        │                             │   - per_tx_limit             │
   ┌─────────┐   pay(to, amount)      │   - period_limit/period_secs │
   │  AGENT  │ ─────────────────────▶ │   - expires_at               │
   └─────────┘                        │   - allowlist                │
        │      request_approval(...)  │   - active                   │
        └───────────────────────────▶ └──────────────┬───────────────┘
                                                     │ token transfer
                                                     ▼
                                              ┌─────────────┐
                                              │  RECIPIENT  │
                                              └─────────────┘
```

### Policy

Each agent has one `Policy`:

```rust
pub struct Policy {
    pub token: Address,           // the only token this agent may spend
    pub per_tx_limit: i128,       // max amount for a single autonomous payment
    pub period_limit: i128,       // max cumulative autonomous spend per window
    pub period_secs: u64,         // window length in seconds (e.g. 86400 = 1 day)
    pub expires_at: u64,          // ledger timestamp after which the policy is invalid
    pub allowlist_enabled: bool,  // if true, recipients must be allowlisted
    pub active: bool,             // false after revoke()
}
```

Spending is tracked per agent in a `SpendWindow`:

```rust
pub struct SpendWindow {
    pub window_start: u64,  // ledger timestamp when the current window began
    pub spent: i128,        // autonomous spend inside the current window
}
```

When `period_secs` has elapsed since `window_start`, the window resets.

### Autonomous Payment (`pay`)

When the agent calls `pay`, the contract checks the following, in order of concern:

1. The contract is initialized and a policy exists for the agent.
2. The policy is `active` (not revoked) and not past `expires_at`.
3. `amount > 0`.
4. `amount <= per_tx_limit`. Otherwise the call fails with `ExceedsPerTx` (#7).
5. `spent + amount <= period_limit` for the current window. Otherwise the call fails with `ExceedsPeriod` (#8).
6. If the allowlist is enabled, the recipient is allowed. Otherwise the call fails with `RecipientNotAllowed` (#9).
7. The vault holds enough of the policy token. Otherwise the call fails with `InsufficientBalance` (#10).

If every check passes, the vault transfers the tokens to the recipient, updates `spent`, and emits a `paid` event.

### Approval Flow (`request_approval` → `approve_request` / `reject_request`)

```text
Agent: pay(200)              ──▶  rejected: ExceedsPerTx (#7)
Agent: request_approval(200) ──▶  request #1 created (Pending), event req_new
Owner: approve_request(1)    ──▶  request #1 Approved, 200 transferred, event req_ok
   or  reject_request(1)     ──▶  request #1 Rejected, nothing transferred, event req_no
```

Only `Pending` requests can be approved or rejected. Any other state returns `RequestNotPending` (#12).

---

## Live on Testnet

| Item | Value |
|---|---|
| Network | Stellar **testnet** (protocol 30) |
| Contract ID | `CDSCDJYZQ3RKKLZS274VCGHK4ATFQ2MQYTVOQCC7PFHIZ2LTZUEAHUS2` |
| Wasm ID | `43995690d1eb071c8d0b44474375595dfe5c9d2271a25c24bde29d9e40429532` |
| Explorer | [stellar.expert: AgentLeash contract](https://stellar.expert/explorer/testnet/contract/CDSCDJYZQ3RKKLZS274VCGHK4ATFQ2MQYTVOQCC7PFHIZ2LTZUEAHUS2) |
| Demo token | Testnet XLM SAC `CDLZFC3SYJYDZT7K67VZ75HPJVIEUVNIXF47ZG2FB2RMQQVU2HHGCYSC` |
| Contract version | Query on-chain with `version()` (see below) |
| Coordinator contract | `CA2YXO7IMJN3XXLYZWJMVUPWBEMRVVU5WXPFXZXTUWQEP5ZVHSXOIXUJ` (deployed 2026-12-15) |
| Coordinator explorer | [stellar.expert: Coordinator contract](https://stellar.expert/explorer/testnet/contract/CA2YXO7IMJN3XXLYZWJMVUPWBEMRVVU5WXPFXZXTUWQEP5ZVHSXOIXUJ) |

Query the deployed version:

```bash
stellar contract invoke \
  --id CDSCDJYZQ3RKKLZS274VCGHK4ATFQ2MQYTVOQCC7PFHIZ2LTZUEAHUS2 \
  --network testnet \
  --source <your-testnet-identity> \
  -- version
```

> ⚠️ Testnet only. No mainnet deployment and no real funds.

---

## One Task, Many Agents, One Payment (Coordinator)

`contracts/coordinator/` is a second Soroban contract that turns the vault into a multi-agent settlement layer. The owner defines a task — vault, token, authorized worker agents, allowed vendors, maximum amount, deadline — and sets a vault policy whose **agent is the coordinator contract**. Workers then race to settle: the first valid `settle_task` records the winner and calls the vault's `pay` as its direct invoker, so the owner's caps, expiry, and revocation still apply. A second settlement is rejected with `TaskAlreadySettled` (#3). The coordinator also verifies the recipient's token balance rises by exactly the settled amount across the vault call, so a fake vault that returns `Ok` without transferring cannot produce a `Settled` record.

**Live on testnet (2026-12-15):** two scripted workers raced one task (max 200 stroops). Worker A settled 150 stroops to Vendor Alpha; Worker B's settlement of the same task was rejected with `Error(Contract, #3)`. Vendor Alpha's balance rose by exactly 150 stroops, Vendor Beta's by 0.

- Settlement tx: https://stellar.expert/explorer/testnet/tx/d0bc7cc17f46b936f32ac9d324875b1d503a16279a399ca1f7276a4c00085759
- Create-task tx: https://stellar.expert/explorer/testnet/tx/d89113b7442dc7d4b50c5d244415a23e09403218007b1b59e81750e197d346eb
- Run it yourself: `python coordinator_demo.py` (log: `coordinator_demo_run.log`)

Honest limits: the guarantee is per (owner, task ID) through this coordinator — separate task IDs or independently authorized payments are outside it. There is no cheapest-price guarantee and no verification that the underlying work was done; the attestation proves the recipient was paid exactly the settled amount, not that a particular vault funded it (the owner chooses the vault). Fee-on-transfer tokens are unsupported. See `contracts/coordinator/README.md` for the full invariant and bounds.

---

## Quickstart

### Prerequisites

| Tool | Version used |
|---|---|
| Rust | 1.100.1 |
| stellar-cli | 30.0.1 |
| soroban-sdk | 30.0.0 (pinned in `Cargo.toml`) |
| Python | 3.12 (inspected demo runtime) |
| stellar-sdk (Python) | 17.0.2 (inspected demo runtime) |

```bash
# Rust Wasm target used by stellar-cli 30
rustup target add wasm32v1-none

# Stellar CLI
cargo install --locked stellar-cli --version 30.0.1

# Python SDK for the deploy and demo scripts. If `python` is not on your
# PATH, use `python3` to create a venv, or run the demo with an existing
# venv's interpreter, e.g. `~/workspace/crypto/.venv/bin/python agent_demo.py`
# from the repository root.
python3 -m venv .venv
.venv/bin/pip install stellar-sdk==17.0.2
```

### Build

```bash
stellar contract build
```

The optimized Wasm is written under `target/wasm32v1-none/release/`.

### Test

```bash
cargo test --workspace
```

Expected result: **37 passed, 0 failed** (20 vault + 17 coordinator).

### Deploy

```bash
python deploy.py
```

`deploy.py` uploads the Wasm, deploys a new contract instance to testnet, calls `init(admin=deployer)` immediately, and only then writes the new contract ID to `contract_id.txt`. If init fails, the instance ID is printed for manual recovery, `contract_id.txt` is left unchanged, and the script exits nonzero — a created-but-uninitialized instance is never recorded as the active deployment. If you only want to try the existing deployment, skip this step and use the contract ID above.

### Run the Agent Demo

From the repository root, set `AGENTLEASH_OWNER_SECRET` to a testnet owner secret for an account funded with more than 10 testnet XLM: 10 XLM funds the two new accounts (5 XLM each) plus transaction fees and the owner's account reserve, so keep a margin above 10. The demo needs access to the Stellar testnet RPC at `https://soroban-testnet.stellar.org` and an initialized AgentLeash v2 deployment. To override the built-in contract ID, put the target contract ID in `contract_id.txt` at the repository root.

```bash
python agent_demo.py
```

Each full run funds two fresh accounts (the agent and the recipient) with 5 testnet XLM each and deposits 1,000 stroops into the vault. The script keeps both generated keys only in memory. A successful run pays out 250 stroops and adds a net 750 stroops to the owner's existing vault balance. It leaves an inactive policy and an approved request. A failure after payment and before revocation can leave the policy active if best-effort revocation fails. A failure after request creation can leave a pending request even if cleanup revokes the policy. A failure before the first payment (for example, the deposit failing) can leave the two funded accounts and any deposit already made on testnet with their keys lost when the process exits. The demo checks that the contract is initialized before funding any accounts and aborts with a clear error if it is not, so a fresh uninitialized deployment cannot strand funds this way. The probe simulates `init(owner)` without signing or submitting: an initialized instance fails simulation with `AlreadyInitialized` (#14), an uninitialized one succeeds. (`version()` and `get_balance()` cannot prove init — neither checks it.)

The vendor is an **in-process demo fixture**. Its credits are simulated and it makes no external vendor or API calls. All transfers use testnet XLM.

1. **Autonomous purchase.** The agent buys 10 demo credits for 50 stroops under the 100-stroop per-payment cap. The fixture issues credits after finding a confirmed transfer from the vault with the quoted recipient, asset, and amount.
2. **Cap enforcement.** The agent simulates a 200-stroop `pay` call. The contract rejects it with `ExceedsPerTx` (#7).
3. **Owner escalation.** The agent calls `request_approval` for 40 demo credits. The script automatically signs and submits a separate testnet approval transaction as the owner. The vault falls by 200 stroops, the recipient gains 200, and autonomous spent stays at 50. The fixture issues 40 more credits after verifying the confirmed transfer.
4. **Revocation.** The owner revokes the agent. A 50-stroop retry that fit the policy before revocation returns `PolicyRevoked` (#3) in testnet RPC simulation.

Confirmed transaction metadata provides evidence of payment, and the script prints testnet explorer links for confirmed transactions. RPC simulation error codes provide evidence of denial. The denied calls remain unsigned and unsubmitted. Balance and spend snapshots come from separate read-only RPC simulations and show the expected changes around payments and steady balances around denials on a quiet testnet vault. Concurrent activity can affect these observations.

There is also a quick sanity check:

```bash
python smoke_test.py
```

---

## Verified Demo Run

This historical testnet run predates the credit fixture and revocation walkthrough. Amounts are in stroops of the testnet XLM SAC.

| # | Actor | Action | Result |
|---|---|---|---|
| 1 | Owner | `deposit(1000)` | Vault balance **1000** |
| 2 | Owner | `set_policy`: per_tx **100**, period **250**, period_secs **86400**, expires **+30 days**, allowlist **off**, **active** | Policy stored |
| 3 | Agent | `pay(50)` | ✅ Success. Vault **950**, spent **50**, recipient received **50** |
| 4 | Agent | `pay(200)` | ❌ Testnet RPC simulation returned `ExceedsPerTx` (**#7**) |
| 5 | Agent | `request_approval(200)` | Request **#1** created (**Pending**) |
| 6 | Owner | `approve_request(1)` | ✅ **Approved**. 200 executed, vault **750**, recipient total **250** |
| 7 | Anyone | `remaining()` | **100** |

Notes on the final numbers:

- **Vault:** 1000 − 50 − 200 = **750**
- **Recipient:** 50 + 200 = **250**
- **spent** stays at **50**, because the approved 200 is an Owner override and does not consume the autonomous budget (see [Design Decisions](#design-decisions-and-known-limitations)).
- **`remaining()` = 100.** Period headroom is 250 − 50 = 200, but a single autonomous payment is still capped by `per_tx_limit` = 100, so the agent can spend at most 100 in its next autonomous payment.

### Live run of the current demo (2026-12-12)

The current `agent_demo.py` (API-credit purchase → denial → approval →
revocation) was run live on testnet on 2026-12-12, exit 0. Full log:
`demo_run_v2.log`; video replay: `demo_video_v2.mp4` (30.1s). The vault
started at 750 stroops (residue of the historical run above), so the
deposit brought it to 1,750 and the run ended at 1,500 — the documented
net +750 per run. Request ID was #2.

| Step | Result | Transaction |
|---|---|---|
| Create agent + recipient | Confirmed, ledger 6202195 | `3bb3d3e51aa7494f64a72e8b507bdb4046c294bfadbebcaa32949ed52c125c56` |
| `deposit(1000)` | Vault 1,750 | `a278b24a1de3e13d99a3f753bb427f71f3a7a100b2514a722c5fc89ee9044bea` |
| `set_policy` (100 / 250 per day) | Stored | `393cf2f0d4e633f00a40ced1bfb10c8b11de9f61f7a5feca55c7bb0140ab1663` |
| `pay(50)` for 10 credits | Vault 1,700, spent 50, credits issued after transfer verification | `a85e2ecc310e866fe263033012dad816a2c6977dc514a147099ff25086e9b62e` |
| `pay(200)` vs cap | Denied `ExceedsPerTx` (#7), balances unchanged, not submitted | — |
| `request_approval(200)` | Request #2 | `104ecd40d95bf4cf2d2bfe60e66458ed31522e3a6330216bfeee7c47fe5b9d6d` |
| `approve_request(2)` | Vault 1,500, spent stays 50, 40 credits issued | `56683d61597d295f5a4964925c765b2366608df8804abc003f40158f160e858b` |
| `revoke` + retry `pay(50)` | Revoke confirmed; retry denied `PolicyRevoked` (#3), balances unchanged | `256a587b6237f7e5aa8c294f345fe355d36ede69eba5ab41856a9d77b1c8132d` |

---

## Contract API

### Functions

| Function | Caller (auth) | Args | Returns |
|---|---|---|---|
| `init` | Owner | `owner: Address` | `Result<(), Error>` |
| `version` | Anyone | none | `u32` |
| `deposit` | Owner | `token: Address, amount: i128` | `Result<(), Error>` |
| `withdraw` | Owner | `token: Address, amount: i128` | `Result<(), Error>` |
| `set_policy` | Owner | `agent: Address, token: Address, per_tx_limit: i128, period_limit: i128, period_secs: u64, expires_at: u64, allowlist_enabled: bool` | `Result<(), Error>` |
| `revoke` | Owner | `agent: Address` | `Result<(), Error>` |
| `set_recipient` | Owner | `agent: Address, recipient: Address, allowed: bool` | `Result<(), Error>` |
| `approve_request` | Owner | `id: u64` | `Result<(), Error>` |
| `reject_request` | Owner | `id: u64` | `Result<(), Error>` |
| `pay` | Agent | `agent: Address, to: Address, amount: i128` | `Result<(), Error>` |
| `request_approval` | Agent | `agent: Address, to: Address, amount: i128` | `Result<u64, Error>` (request ID) |
| `get_balance` | Anyone | `token: Address` | `i128` |
| `get_policy` | Anyone | `agent: Address` | `Result<Policy, Error>` |
| `get_spent` | Anyone | `agent: Address` | `SpendWindow` |
| `remaining` | Anyone | `agent: Address` | `Result<i128, Error>` |
| `get_request` | Anyone | `id: u64` | `Result<ApprovalRequest, Error>` |
| `is_recipient_allowed` | Anyone | `agent: Address, recipient: Address` | `bool` |

`pay` and `request_approval` take **no token argument**. The token is always the one fixed in the agent's policy.

### Events

| Event | Emitted by |
|---|---|
| `deposit` | `deposit` |
| `withdraw` | `withdraw` |
| `policy_set` | `set_policy` |
| `revoked` | `revoke` |
| `paid` | `pay` |
| `req_new` | `request_approval` |
| `req_ok` | `approve_request` |
| `req_no` | `reject_request` |

An off-chain Owner dashboard or notifier can subscribe to `req_new` to alert the Owner when an agent needs approval.

### Error Codes

| Code | Name | Meaning |
|---|---|---|
| 1 | `NotInitialized` | `init` has not been called |
| 2 | `PolicyNotFound` | No policy exists for this agent |
| 3 | `PolicyRevoked` | The policy was revoked by the Owner |
| 4 | `PolicyExpired` | The ledger time is past `expires_at` |
| 5 | `TokenMismatch` | The token does not match the policy token |
| 6 | `InvalidAmount` | The amount is zero or negative |
| 7 | `ExceedsPerTx` | The amount is greater than `per_tx_limit` |
| 8 | `ExceedsPeriod` | The payment would exceed `period_limit` in the current window |
| 9 | `RecipientNotAllowed` | The allowlist is on and the recipient is not allowed |
| 10 | `InsufficientBalance` | The vault lacks funds for this payment or withdrawal |
| 11 | `RequestNotFound` | No approval request has this ID |
| 12 | `RequestNotPending` | The request was already approved or rejected |
| 13 | `Unauthorized` | The caller is not permitted to perform this action |
| 14 | `AlreadyInitialized` | `init` was already called |

---

## Design Decisions and Known Limitations

We prefer to be explicit about trade-offs.

### Design Decisions

- **Custodial vault.** The contract holds the deposited funds. The Owner sets the policy that limits how much of those vault funds the agent can spend autonomously.
- **One token per policy.** The token is fixed when the policy is set. `pay` and `request_approval` take no token argument, so an agent cannot be tricked into spending a different asset.
- **Approved payments do not count toward the period window.** The period limit caps **autonomous** (unapproved) spending. An Owner-approved payment is an explicit Owner override, so it does not consume the agent's autonomous budget. As a result, `remaining()` reflects the **autonomous budget only**. In the demo, the vault paid out 250 in total, but `spent` is 50.
- **Revocation blocks new agent spending and requests.** `revoke` sets `active` to `false`. New `pay` and `request_approval` calls under that policy fail with `PolicyRevoked` (#3). The Owner can still approve or reject existing pending requests.
- **Events for observability.** Every state-changing action emits an event, so off-chain tooling can track spending and pending approvals without polling storage.

### Known Limitations

- **Testnet only.** No mainnet deployment and no mainnet funds.
- **No audit.** This is hackathon and demo quality code. Do not use it to secure real value.
- **Single token per policy.** An agent that needs to spend multiple assets would need one policy per asset, which the current design does not support per agent.
- **Approved spend is not rate-limited.** Because approvals bypass the period window, the Owner is the only safeguard on approved amounts. This is intentional, but worth knowing.
- **Custodial model.** The Owner must trust the contract code with the deposited funds, and funds must be pre-deposited before the agent can spend.
- **Pending approvals survive revocation and expiry.** Revocation blocks new `pay` and `request_approval` calls, but an already-pending request can still be approved or rejected by the Owner afterwards, and pending requests have no approval deadline. The agent can propose a payment outside its autonomous limits or recipient allowlist; the Owner authorizes the recorded terms, so a stale request still requires Owner review, and the Owner must reject stale pending requests explicitly. Two unit tests pin this exact boundary (revocation and expiry). Proposed after submission: a vendor-signed quote that the agent can redeem once after owner approval, before expiry and while the same policy version remains active — revocation would then invalidate an approved quote that has not yet settled.
- **Demo vendor trust boundary.** The demo vendor is an in-process fixture: it checks the confirmed vault transfer (recipient, asset, exact amount) before issuing simulated credits, and tracks used receipts in process memory. It is not an external merchant integration.

---

## Project Layout

```text
.
├── contracts/
│   ├── agentleash/
│   │   └── src/
│   │       ├── lib.rs        # Contract: vault, policies, spend window, approvals, events
│   │       └── test.rs       # Unit tests (20/20 passing)
│   └── coordinator/
│       ├── README.md         # Invariant, limits, attestation design
│       └── src/
│           ├── lib.rs        # One task, many agents, one payment
│           └── test.rs       # Unit tests (17/17 passing)
├── deploy.py                 # Uploads the Wasm and deploys to Stellar testnet
├── smoke_test.py             # Quick sanity checks against a deployed contract
├── agent_demo.py             # End-to-end Owner / Agent / Approval demo (needs AGENTLEASH_OWNER_SECRET)
├── deploy_coordinator.py     # Deploys the coordinator contract to testnet
├── coordinator_demo.py       # Live two-worker race demo (exactly one payment)
├── coordinator_demo_run.log  # Live testnet run log (2026-12-15)
├── coordinator_id.txt        # Deployed coordinator contract ID
├── demo_run_v2.log           # Live testnet run log (2026-12-12)
├── demo_video_v2.mp4         # 30.1s replay of the v2 run (render_video.py)
├── DEMO-VIDEO-SCRIPT.md      # Captions / narration script for the video
├── DORAHACKS-SUBMISSION.md   # BUIDL submission draft
└── README.md
```

---

## License

[MIT](LICENSE)

---

## Current Status / Dashboard
> Updated: 2026-12-15 ~04:00 KST (Jay approved proceeding 2026-12-15: coordinator deployed to testnet + live two-worker demo passed; GitHub push + DoraHacks submit remain)

| Item | State |
| --- | --- |
| Status | `in_progress` (tracker id 5) — Tier S ready to submit |
| Tests | **37/37 passing** workspace-wide after Claude ping-pong fixes (vault + coordinator prototype, local only) — vault `lib.rs` byte-identical, no redeploy. Coordinator DEPLOYED 2026-12-15 (`CA2YXO7IMJN3XXLYZWJMVUPWBEMRVVU5WXPFXZXTUWQEP5ZVHSXOIXUJ`), live demo passed: Worker A settled 150 stroops, Worker B rejected `TaskAlreadySettled` #3, vendor deltas +150/0 (settlement tx `d0bc7cc1...`). Submit target 2026-12-27 (deadline 2026-12-29) |
| Testnet contract | `CDSCDJYZQ3RKKLZS274VCGHK4ATFQ2MQYTVOQCC7PFHIZ2LTZUEAHUS2` (no redeploy) |
| deploy.py init fix | Done: calls `init(admin=deployer)` after create, writes `contract_id.txt` only after init succeeds, exits nonzero otherwise. Not live-deployed (by design — no new contract). Demo probe fixed too: simulates `init`, expects `AlreadyInitialized` (#14); the old `get_balance` probe could not detect an uninitialized instance |
| Live demo run | Done 2026-12-12, exit 0 (`demo_run_v2.log`): purchase 50 → denial `ExceedsPerTx` #7 → request #2 → approval 200 (spent flat 50) → revoke → retry denial `PolicyRevoked` #3. Vault 750 → 1,750 → 1,500 (net +750) |
| Demo video | `demo_video_v2.mp4` rendered from the live log (30.1s, 1280x720, frames verified); old `demo_video.mp4` kept. Script: `DEMO-VIDEO-SCRIPT.md` |
| DoraHacks prep | Complete BUIDL draft at `DORAHACKS-SUBMISSION.md`. Tier S ready to submit now: YES |
| Stale-approval gap | Decision (Astra plan 2026-12-12): keep deployed contract; leave disclosed, no contract change/redeploy for this submission. Revocation blocks new pay/request; owner can still approve/reject pending requests — explicit Known Limitations bullet + 2 pinning tests. Quote-bound single-use approval = owner decision by 2026-12-18 (3-4 days + redeploy + new demo/video; originality 5.5/10 now vs ~7/10 if deployed+demonstrated, Astra judgment) |
| Originality pass | 2026-12-12: pitch/proof-line/novelty-vs-precedents wording in README + DoraHacks draft + demo script; no live demo rerun, no video rerender (silent log replay unchanged) |
| Web UI | Cut — demo script + video carry the story |

**Done:** contract, tests 37/37 (workspace), coordinator prototype (local only), English README (corrected + v2 receipts), live demo run with tx receipts, demo video v2, deploy.py init fix, DoraHacks draft.
**Blocked:** none.
**Open items:** Jay submits on DoraHacks with his own login (target 2026-12-27, deadline 2026-12-29); video upload to DoraHacks/YouTube as the form requires.
**Next (Jay):** submit the BUIDL draft on DoraHacks by 2026-12-27 (deadline 2026-12-29).
**Reviews:** `~/workspace/crypto/reviews/agentleash-features-round1.md`, `agentleash-features-round2.md`, `agentleash-codex-round1.md`, `agentleash-codex-round2.md`, `agentleash-master-prompt.md`
