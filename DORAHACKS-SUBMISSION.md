# AgentLeash — DoraHacks BUIDL Draft (Stellar Hacks: Full Orbit)

> Draft prepared 2026-12-12, updated 2026-12-15 for Jay to submit with his
> own DoraHacks login. Deadline: 2026-12-29, target submit 2026-12-27.
> Nothing here has been submitted yet.
> **Ready to submit: YES** — vault + coordinator contracts live on testnet,
> 37/37 tests, two live end-to-end demos with receipts, 30s demo video,
> and an honest README are all in place.

---

## Title

AgentLeash — a spending-limit vault for AI agents on Stellar

## Tagline

Agents pay within policy. For an exception, the owner approves one exact
payment on Soroban and the vault settles it without changing the agent's
budget. Revocation blocks new agent payments and requests.

Proof (testnet, 2026-12-12): request #2 — owner approval paid the vendor
200 stroops, vault balance fell from 1,700 to 1,500, and autonomous spend
stayed at 50. Request: https://stellar.expert/explorer/testnet/tx/104ecd40d95bf4cf2d2bfe60e66458ed31522e3a6330216bfeee7c47fe5b9d6d
Approval: https://stellar.expert/explorer/testnet/tx/56683d61597d295f5a4964925c765b2366608df8804abc003f40158f160e858b

## The Problem

AI agents are increasingly asked to act on our behalf: buying API credits,
paying for data, settling invoices. To do that, they need to move money.
That leaves two bad options:

- **Give the agent a funded key.** If the agent is buggy, prompt-injected,
  or compromised, it can drain the entire balance.
- **Require a human signature for every payment.** Safe, but the agent is
  no longer autonomous, which defeats the purpose.

Agents need bounded autonomy: freedom to spend small amounts on their own,
hard limits enforced by something they cannot override, and a human in the
loop only when a payment goes beyond those limits.

## The Solution

AgentLeash is a Soroban smart contract that acts as a custodial vault with
per-agent spending policies:

- The **contract holds the vault funds**. The agent asks the contract to
  pay; the contract checks the policy on-chain before any transfer.
- **Hard limits are enforced by the contract**: a per-transaction cap, a
  rolling period cap, a policy expiry time, and an optional recipient
  allowlist. The token is fixed in the policy, so an agent cannot be
  tricked into spending a different asset.
- **Over-limit payments require owner approval.** The contract rejects the
  `pay` call; the agent submits a separate `request_approval`, and the
  owner approves or rejects it. Approval executes the payment atomically
  and does not consume the agent's autonomous budget.
- **The owner can revoke an agent at any time.** Revocation blocks new
  `pay` and `request_approval` calls immediately.
- Every state-changing action emits an event, so an owner dashboard or
  notifier can subscribe to approval requests without polling storage.

Spending caps and escalation have precedents on Stellar (deegalabs'
Soroban SpendGuard documents caps, a merchant whitelist and a pause;
nicofains1's SpendGuard proxy routes above-threshold x402 requests to an
operator). Our contribution is the exception lifecycle inside the vault:
the agent records the exact payment terms on-chain, and one owner
approval both closes that request and transfers that exact payment,
without raising limits or consuming the autonomous budget.

**New (2026-12-15): one task, many agents, one payment.** A second
contract, the coordinator, turns the vault into a multi-agent settlement
layer. The owner defines a task (authorized workers, allowed vendors, max
amount, deadline) and sets a vault policy whose agent is the coordinator
contract itself — no vault change needed, because policies are keyed by
(owner, agent). Competing worker agents race to settle; the first valid
settlement wins and pays through the vault under the owner's caps, and a
second settlement is rejected on-chain. The coordinator also verifies the
recipient's balance rises by exactly the settled amount, so a fake vault
cannot fake a settlement record.

## How It Works

1. Owner deposits funds into the vault and sets an agent policy
   (per-tx cap, period cap, expiry, optional allowlist).
2. Agent calls `pay` within policy → the vault transfers to the recipient.
3. Agent calls `pay` over the cap → rejected (`ExceedsPerTx`); the agent
   calls `request_approval` instead.
4. Owner calls `approve_request` → payment executes; or
   `reject_request` → nothing moves.
5. Owner calls `revoke` → the agent's next payment is denied
   (`PolicyRevoked`), even if it fit the policy before revocation.

## Live on Testnet

- Network: Stellar testnet (protocol 30)
- Vault contract ID: `CDSCDJYZQ3RKKLZS274VCGHK4ATFQ2MQYTVOQCC7PFHIZ2LTZUEAHUS2`
- Explorer: https://stellar.expert/explorer/testnet/contract/CDSCDJYZQ3RKKLZS274VCGHK4ATFQ2MQYTVOQCC7PFHIZ2LTZUEAHUS2
- Coordinator contract ID: `CA2YXO7IMJN3XXLYZWJMVUPWBEMRVVU5WXPFXZXTUWQEP5ZVHSXOIXUJ`
- Coordinator explorer: https://stellar.expert/explorer/testnet/contract/CA2YXO7IMJN3XXLYZWJMVUPWBEMRVVU5WXPFXZXTUWQEP5ZVHSXOIXUJ
- GitHub: https://github.com/jayhahn1/agentleash
- Demo video: `demo_video_v2.mp4` in the repository (30.1s, terminal
  replay of the live run below; script in `DEMO-VIDEO-SCRIPT.md`)

## Verified Demo Run (2026-12-12, live testnet)

One run of `agent_demo.py` shows the full story — an agent buying
(simulated) API credits, with the vendor fixture issuing credits only
after verifying the confirmed on-chain transfer (recipient, asset, exact
amount). Amounts in stroops of testnet XLM.

| Step | Action | Result | Transaction |
|---|---|---|---|
| Setup | Create agent + recipient accounts (5 testnet XLM each) | Confirmed, ledger 6202195 | https://stellar.expert/explorer/testnet/tx/3bb3d3e51aa7494f64a72e8b507bdb4046c294bfadbebcaa32949ed52c125c56 |
| Deposit | Owner deposits 1,000 | Vault 750 → 1,750 | https://stellar.expert/explorer/testnet/tx/a278b24a1de3e13d99a3f753bb427f71f3a7a100b2514a722c5fc89ee9044bea |
| Policy | per-tx 100, period 250/day | Policy stored | https://stellar.expert/explorer/testnet/tx/393cf2f0d4e633f00a40ced1bfb10c8b11de9f61f7a5feca55c7bb0140ab1663 |
| Purchase | Agent pays 50 for 10 credits | Vault 1,700, spent 50, credits issued after transfer verification | https://stellar.expert/explorer/testnet/tx/a85e2ecc310e866fe263033012dad816a2c6977dc514a147099ff25086e9b62e |
| Denial | Agent tries 200 vs 100 cap | Rejected `ExceedsPerTx` (#7) in RPC simulation; balances unchanged; nothing submitted | — |
| Escalation | Agent requests approval for 200 (40 credits) | Request #2 created | https://stellar.expert/explorer/testnet/tx/104ecd40d95bf4cf2d2bfe60e66458ed31522e3a6330216bfeee7c47fe5b9d6d |
| Approval | Owner approves request #2 | Vault 1,500, vendor +200, autonomous spent stays 50, 40 credits issued | https://stellar.expert/explorer/testnet/tx/56683d61597d295f5a4964925c765b2366608df8804abc003f40158f160e858b |
| Revocation | Owner revokes; agent retries 50 | Revoke confirmed; retry denied `PolicyRevoked` (#3) in simulation; balances unchanged | https://stellar.expert/explorer/testnet/tx/256a587b6237f7e5aa8c294f345fe355d36ede69eba5ab41856a9d77b1c8132d |

Full log: `demo_run_v2.log` in the repository.

## Coordinator Demo Run (2026-12-15, live testnet)

One run of `coordinator_demo.py`: the owner deposits 1,000 stroops, sets a
policy whose agent is the coordinator, and creates one task (max 200
stroops) for two workers and two vendors. Worker A settles 150 stroops to
Vendor Alpha; Worker B's settlement of the same task is rejected with
`TaskAlreadySettled` (#3). Vendor Alpha's balance rises by exactly 150,
Vendor Beta's by 0 — exactly one payment for one task.

| Step | Result | Transaction |
|---|---|---|
| Create task | Task open, max 200 | https://stellar.expert/explorer/testnet/tx/d89113b7442dc7d4b50c5d244415a23e09403218007b1b59e81750e197d346eb |
| Worker A settles 150 | Settled, Vendor Alpha +150 | https://stellar.expert/explorer/testnet/tx/d0bc7cc17f46b936f32ac9d324875b1d503a16279a399ca1f7276a4c00085759 |
| Worker B settles same task | Rejected `TaskAlreadySettled` (#3) in simulation; Vendor Beta +0 | — |

Full log: `coordinator_demo_run.log` in the repository.

## Test Results

- `cargo test --workspace`: **37 passed, 0 failed** (20 vault + 17
  coordinator: race in both orders, fake-vault attestation rejection,
  auth boundaries, task bounds, cancellation/expiry terminality, vault
  error mapping). Vault coverage: (pay success, per-tx and period
  caps, expiry, revocation, allowlist on/off, approval approve/reject,
  non-owner approval rejection, insufficient balance, token mismatch,
  invalid amount, period reset, remaining-budget math, balance isolation,
  independent request IDs, and two boundary tests pinning that pending
  requests survive revocation/expiry under owner control while new agent
  calls are blocked and autonomous spend stays unchanged).
- Live testnet demo above: exit 0, all balance/spent deltas verified by
  the script around every step.
- `deploy.py` now calls `init` immediately after creating the instance
  and only records the contract ID after init succeeds; the demo also
  probes initialization (simulated `init` must fail with
  `AlreadyInitialized` #14) before funding any accounts.

## Honest Limitations

- Testnet only; no mainnet deployment, no real funds, no audit.
- The demo vendor is an in-process fixture with simulated credits; the
  owner approval in the demo is signed automatically by the script as a
  separate testnet transaction, not a live human click.
- Revocation blocks new agent spending and requests, but the owner can
  still approve or reject an already-pending request, and pending
  requests have no approval deadline. For this submission the behavior is
  disclosed and pinned by tests rather than hidden; the planned fix is
  below.
- One token per policy; approved payments are not rate-limited (the owner
  is the safeguard on approved amounts, by design).
- The coordinator's exactly-one guarantee is per (owner, task ID) through
  that coordinator; separate task IDs or independently authorized payments
  are outside it. It does not guarantee the cheapest price or verify the
  underlying work was done, and fee-on-transfer tokens are unsupported.

## What's Next

- A vendor-signed quote that the agent can redeem once after owner
  approval, before expiry and while the same policy version remains
  active — revocation would then invalidate an approved quote that has
  not yet settled.
- An owner console (pending-approval inbox driven by `req_new` events)
  with a real wallet signing flow.
- Per-agent allocations inside a shared vault, and multi-token policies.
- Mainnet readiness: audit, TTL/archival review, and a production
  deployment checklist.

## Tech Stack

Soroban (soroban-sdk 30.0.0, protocol 30), Rust contract, Python
stellar-sdk 17.0.2 for deploy/demo scripts, Stellar testnet XLM SAC as
the demo token.
