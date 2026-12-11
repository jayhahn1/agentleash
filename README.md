# AgentLeash

> **A spending-limit vault for AI agents on Stellar.** An Owner deposits funds and sets a per-agent spending policy. Over-limit payments become approval requests that the Owner must approve, and the Owner can revoke an agent instantly.

![Network](https://img.shields.io/badge/network-Stellar%20testnet-blue)
![Protocol](https://img.shields.io/badge/protocol-30-blueviolet)
![soroban-sdk](https://img.shields.io/badge/soroban--sdk-30.0.0-orange)
![stellar-cli](https://img.shields.io/badge/stellar--cli-30.0.1-orange)
![Tests](https://img.shields.io/badge/tests-18%2F18%20passing-brightgreen)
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

- **The agent never holds funds.** Money sits in the contract. The agent can only ask the contract to pay, and the contract checks the policy on-chain.
- **Hard limits are enforced by the contract.** These include a per-transaction cap, a rolling period cap, an expiry time, and an optional recipient allowlist.
- **Over-limit payments do not fail silently.** The agent can turn them into **approval requests**. The Owner approves or rejects each request, and an approval executes the payment atomically.
- **There is a kill switch.** The Owner can `revoke` an agent's policy at any time, and any further `pay` call fails immediately.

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

## Quickstart

### Prerequisites

| Tool | Version used |
|---|---|
| Rust | 1.100.1 |
| stellar-cli | 30.0.1 |
| soroban-sdk | 30.0.0 (pinned in `Cargo.toml`) |
| Python | 3.x |
| stellar-sdk (Python) | latest |

```bash
# Rust Wasm target used by stellar-cli 30
rustup target add wasm32v1-none

# Stellar CLI
cargo install --locked stellar-cli --version 30.0.1

# Python SDK for the deploy and demo scripts
pip install stellar-sdk
```

### Build

```bash
stellar contract build
```

The optimized Wasm is written under `target/wasm32v1-none/release/`.

### Test

```bash
cargo test
```

Expected result: **18 passed, 0 failed.**

### Deploy

```bash
python deploy.py
```

`deploy.py` uploads the Wasm and deploys a new contract instance to testnet. If you only want to try the existing deployment, skip this step and use the contract ID above.

### Run the Agent Demo

`agent_demo.py` drives the full Owner → Agent → Approval flow against testnet. It requires the Owner's **testnet** secret key in an environment variable:

```bash
# Generate and fund a testnet identity if you don't have one
stellar keys generate demo-owner --network testnet --fund
export AGENTLEASH_OWNER_SECRET="$(stellar keys show demo-owner)"

python agent_demo.py
```

> 🔐 Only use a **testnet** secret key here. Never put a mainnet secret in an environment variable for a demo script.

There is also a quick sanity check:

```bash
python smoke_test.py
```

---

## Verified Demo Run

The following was measured on testnet with `agent_demo.py`. Amounts are in stroops of the testnet XLM SAC.

| # | Actor | Action | Result |
|---|---|---|---|
| 1 | Owner | `deposit(1000)` | Vault balance **1000** |
| 2 | Owner | `set_policy`: per_tx **100**, period **250**, period_secs **86400**, expires **+30 days**, allowlist **off**, **active** | Policy stored |
| 3 | Agent | `pay(50)` | ✅ Success. Vault **950**, spent **50**, recipient received **50** |
| 4 | Agent | `pay(200)` | ❌ Rejected with `ExceedsPerTx` (**#7**) |
| 5 | Agent | `request_approval(200)` | Request **#1** created (**Pending**) |
| 6 | Owner | `approve_request(1)` | ✅ **Approved**. 200 executed, vault **750**, recipient total **250** |
| 7 | Anyone | `remaining()` | **100** |

Notes on the final numbers:

- **Vault:** 1000 − 50 − 200 = **750**
- **Recipient:** 50 + 200 = **250**
- **spent** stays at **50**, because the approved 200 is an Owner override and does not consume the autonomous budget (see [Design Decisions](#design-decisions-and-known-limitations)).
- **`remaining()` = 100.** Period headroom is 250 − 50 = 200, but a single autonomous payment is still capped by `per_tx_limit` = 100, so the agent can spend at most 100 in its next autonomous payment.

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

- **Custodial vault.** Funds sit in the contract, not in the agent's account. The Owner sets the policy, and the agent never holds funds. A compromised agent key can therefore spend at most what its policy allows.
- **One token per policy.** The token is fixed when the policy is set. `pay` and `request_approval` take no token argument, so an agent cannot be tricked into spending a different asset.
- **Approved payments do not count toward the period window.** The period limit caps **autonomous** (unapproved) spending. An Owner-approved payment is an explicit Owner override, so it does not consume the agent's autonomous budget. As a result, `remaining()` reflects the **autonomous budget only**. In the demo, the vault paid out 250 in total, but `spent` is 50.
- **Revocation is instant.** `revoke` flips `active` to `false`, and every subsequent `pay` fails with `PolicyRevoked` (#3).
- **Events for observability.** Every state-changing action emits an event, so off-chain tooling can track spending and pending approvals without polling storage.

### Known Limitations

- **Testnet only.** No mainnet deployment and no mainnet funds.
- **No audit.** This is hackathon and demo quality code. Do not use it to secure real value.
- **Single token per policy.** An agent that needs to spend multiple assets would need one policy per asset, which the current design does not support per agent.
- **Approved spend is not rate-limited.** Because approvals bypass the period window, the Owner is the only safeguard on approved amounts. This is intentional, but worth knowing.
- **Custodial model.** The Owner must trust the contract code with the deposited funds, and funds must be pre-deposited before the agent can spend.

---

## Project Layout

```text
.
├── contracts/
│   └── agentleash/
│       └── src/
│           ├── lib.rs        # Contract: vault, policies, spend window, approvals, events
│           └── test.rs       # Unit tests (18/18 passing)
├── deploy.py                 # Uploads the Wasm and deploys to Stellar testnet
├── smoke_test.py             # Quick sanity checks against a deployed contract
├── agent_demo.py             # End-to-end Owner / Agent / Approval demo (needs AGENTLEASH_OWNER_SECRET)
└── README.md
```

---

## License

[MIT](LICENSE)
