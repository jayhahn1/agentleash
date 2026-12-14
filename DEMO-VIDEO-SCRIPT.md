# AgentLeash — Demo Video Script (v2)

Video: `demo_video_v2.mp4` (30.1s, 1280x720, 30fps, H.264, no audio track).
It is a terminal replay of the live testnet run in `demo_run_v2.log`
(2026-12-12), rendered by `render_video.py demo_run_v2.log demo_video_v2.mp4`.
The captions below are the narration script if a voice-over is added later;
the on-screen text is the unedited demo log.

## Captions / narration

1. **Title (0-3s)** — "AgentLeash: a spending-limit vault for AI agents on
   Stellar. Built for Stellar Hacks: Full Orbit, running on testnet."
2. **Setup** — "The owner deposits 1,000 stroops into the Soroban vault and
   sets the agent's policy: at most 100 stroops per payment, 250 per day.
   The agent never holds the vault funds."
3. **Autonomous purchase** — "The agent buys 10 API credits for 50 stroops,
   inside its cap. The payment confirms on testnet, and only then does the
   vendor issue the credits — after verifying the confirmed transfer's
   recipient, asset, and exact amount."
4. **Cap enforcement** — "The agent tries a 200-stroop payment. The contract
   rejects it: ExceedsPerTx. Vault and vendor balances are unchanged."
5. **Owner escalation** — "For the larger purchase, the agent files an
   approval request. The owner approves it in a separate transaction: the
   vault pays 200 stroops, the vendor issues 40 more credits, and the
   agent's autonomous spent stays flat at 50."
6. **Revocation** — "Finally, the owner revokes the agent. Even a
   50-stroop purchase that fit the policy a moment ago is now denied:
   PolicyRevoked."
7. **End card** — "The owner settled one exception — 200 stroops, with the
   agent's autonomous spend unchanged at 50. After revocation, the agent's
   next 50-stroop payment failed in simulation. Contract
   CDSCDJYZQ3RKKLZS274VCGHK4ATFQ2MQYTVOQCC7PFHIZ2LTZUEAHUS2 on Stellar
   testnet."

## Honesty notes (match the README)

- The vendor is an in-process demo fixture; API credits are simulated.
  All payments are real Stellar testnet transactions (explorer links are
  visible in the log and listed in `DORAHACKS-SUBMISSION.md`).
- The owner approval is signed automatically by the demo script as a
  separate testnet transaction; it is not a live human click.
- Denied calls are shown via testnet RPC simulation error codes
  (ExceedsPerTx #7, PolicyRevoked #3); they are never signed or submitted.
