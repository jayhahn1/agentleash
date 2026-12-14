
#![cfg(test)]

extern crate std;

use super::*;

use soroban_sdk::{

    testutils::{Address as _, Ledger, MockAuth, MockAuthInvoke},

    token::{StellarAssetClient, TokenClient},

    Address, Env, IntoVal, String,

};

// ───────────────────────── Constants ─────────────────────────

const START_TS: u64 = 1_000_000;

const DAY: u64 = 86_400;

const MINT: i128 = 10_000;

const PER_TX: i128 = 100;

const PERIOD_LIMIT: i128 = 250;

// ───────────────────────── Setup ─────────────────────────

struct Setup<'a> {

    env: Env,

    contract_id: Address,

    client: AgentLeashClient<'a>,

    token: Address,

    token_client: TokenClient<'a>,

    owner: Address,

    agent: Address,

    recipient: Address,

}

fn create_token<'a>(env: &Env, admin: &Address) -> (Address, TokenClient<'a>, StellarAssetClient<'a>) {

    let sac = env.register_stellar_asset_contract_v2(admin.clone());

    let addr = sac.address();

    (

        addr.clone(),

        TokenClient::new(env, &addr),

        StellarAssetClient::new(env, &addr),

    )

}

fn setup<'a>() -> Setup<'a> {

    let env = Env::default();

    env.mock_all_auths();

    env.ledger().set_timestamp(START_TS);

    let contract_id = env.register(AgentLeash, ());

    let client = AgentLeashClient::new(&env, &contract_id);

    let admin = Address::generate(&env);

    client.init(&admin);

    let (token, token_client, token_admin) = create_token(&env, &admin);

    let owner = Address::generate(&env);

    let agent = Address::generate(&env);

    let recipient = Address::generate(&env);

    token_admin.mint(&owner, &MINT);

    Setup { env, contract_id, client, token, token_client, owner, agent, recipient }

}

// ─────────── Contract call helpers (if signatures differ, only modify here) ───────────

fn memo(s: &Setup) -> String {

    String::from_str(&s.env, "test")

}

fn deposit(s: &Setup, owner: &Address, token: &Address, amount: i128) {

    s.client.deposit(owner, token, &amount);

}

fn in_contract_balance(s: &Setup, owner: &Address, token: &Address) -> i128 {

    s.client.get_balance(owner, token)

}

fn set_policy_full(

    s: &Setup,

    owner: &Address,

    agent: &Address,

    token: &Address,

    per_tx: i128,

    period_limit: i128,

    period_secs: u64,

    expires_at: u64,

    allowlist_enabled: bool,

) {

    let policy = Policy {

        token: token.clone(),

        per_tx_limit: per_tx,

        period_limit,

        period_secs,

        expires_at,

        allowlist_enabled,

        active: true,

    };

    s.client.set_policy(owner, agent, &policy);

}

/// Default policy: 100 per transaction, 250 per period (1 day), expires after 30 days, allowlist off

fn set_default_policy(s: &Setup) {

    set_policy_full(

        s,

        &s.owner,

        &s.agent,

        &s.token,

        PER_TX,

        PERIOD_LIMIT,

        DAY,

        START_TS + 30 * DAY,

        false,

    );

}

fn pay(s: &Setup, recipient: &Address, amount: i128) {

    s.client.pay(&s.agent, &s.owner, recipient, &amount, &memo(s));

}

fn try_pay(s: &Setup, recipient: &Address, amount: i128) -> Result<(), Error> {

    match s.client.try_pay(&s.agent, &s.owner, recipient, &amount, &memo(s)) {

        Ok(Ok(_)) => Ok(()),

        Err(Ok(e)) => Err(e),

        other => panic!("unexpected host/conversion error: {:?}", other),

    }

}

fn request(s: &Setup, amount: i128) -> u64 {

    s.client

        .request_approval(&s.agent, &s.owner, &s.recipient, &amount, &memo(s))

}

fn spent(s: &Setup) -> i128 {

    s.client.get_spent(&s.owner, &s.agent).spent

}

// ───────────────────── 1. Successful payment ─────────────────────

#[test]

fn test_pay_success_updates_balance_and_spent() {

    let s = setup();

    deposit(&s, &s.owner, &s.token, 1_000);

    // Verify that the actual tokens moved into the contract

    assert_eq!(s.token_client.balance(&s.owner), MINT - 1_000);

    assert_eq!(s.token_client.balance(&s.contract_id), 1_000);

    assert_eq!(in_contract_balance(&s, &s.owner, &s.token), 1_000);

    set_default_policy(&s);

    pay(&s, &s.recipient, 80);

    assert_eq!(s.token_client.balance(&s.recipient), 80);

    assert_eq!(s.token_client.balance(&s.contract_id), 920);

    assert_eq!(in_contract_balance(&s, &s.owner, &s.token), 920);

    assert_eq!(spent(&s), 80);

    pay(&s, &s.recipient, 50);

    assert_eq!(spent(&s), 130);

    assert_eq!(in_contract_balance(&s, &s.owner, &s.token), 870);

}

// ───────────────────── 2. Per-transaction limit exceeded ─────────────────────

#[test]

fn test_exceeds_per_tx() {

    let s = setup();

    deposit(&s, &s.owner, &s.token, 1_000);

    set_default_policy(&s);

    assert_eq!(try_pay(&s, &s.recipient, PER_TX + 1), Err(Error::ExceedsPerTx));

    // State unchanged on failure

    assert_eq!(in_contract_balance(&s, &s.owner, &s.token), 1_000);

    assert_eq!(spent(&s), 0);

    // Boundary value is allowed

    assert_eq!(try_pay(&s, &s.recipient, PER_TX), Ok(()));

}

// ───────────────────── 3. Period limit exceeded ─────────────────────

#[test]

fn test_exceeds_period() {

    let s = setup();

    deposit(&s, &s.owner, &s.token, 1_000);

    set_default_policy(&s);

    pay(&s, &s.recipient, 100);

    pay(&s, &s.recipient, 100); // spent = 200

    assert_eq!(try_pay(&s, &s.recipient, 100), Err(Error::ExceedsPeriod));

    assert_eq!(spent(&s), 200);

    // Allowed up to the remaining period limit (50)

    assert_eq!(try_pay(&s, &s.recipient, 50), Ok(()));

    assert_eq!(spent(&s), 250);

    assert_eq!(try_pay(&s, &s.recipient, 1), Err(Error::ExceedsPeriod));

}

// ───────────────────── 4. Reset after the period elapses ─────────────────────

#[test]

fn test_period_reset_after_time_passes() {

    let s = setup();

    deposit(&s, &s.owner, &s.token, 1_000);

    set_default_policy(&s);

    pay(&s, &s.recipient, 100);

    pay(&s, &s.recipient, 100);

    pay(&s, &s.recipient, 50); // 250 used up

    assert_eq!(try_pay(&s, &s.recipient, 1), Err(Error::ExceedsPeriod));

    // Still within the period (not yet reset)

    s.env.ledger().set_timestamp(START_TS + DAY - 1);

    assert_eq!(try_pay(&s, &s.recipient, 1), Err(Error::ExceedsPeriod));

    // Period elapsed → reset

    s.env.ledger().set_timestamp(START_TS + DAY + 1);

    assert_eq!(try_pay(&s, &s.recipient, 100), Ok(()));

    assert_eq!(spent(&s), 100);

    assert_eq!(s.token_client.balance(&s.recipient), 350);

}

// ───────────────────── 5. Expired policy ─────────────────────

#[test]

fn test_policy_expired() {

    let s = setup();

    deposit(&s, &s.owner, &s.token, 1_000);

    set_policy_full(

        &s, &s.owner, &s.agent, &s.token,

        PER_TX, PERIOD_LIMIT, DAY,

        START_TS + 100, // expires after 100 seconds

        false,

    );

    assert_eq!(try_pay(&s, &s.recipient, 10), Ok(()));

    s.env.ledger().set_timestamp(START_TS + 101);

    assert_eq!(try_pay(&s, &s.recipient, 10), Err(Error::PolicyExpired));

    assert_eq!(in_contract_balance(&s, &s.owner, &s.token), 990);

}

// ───────────────────── 6. Payment after revoke ─────────────────────

#[test]

fn test_pay_after_revoke() {

    let s = setup();

    deposit(&s, &s.owner, &s.token, 1_000);

    set_default_policy(&s);

    pay(&s, &s.recipient, 10);

    s.client.revoke(&s.owner, &s.agent);

    assert_eq!(try_pay(&s, &s.recipient, 10), Err(Error::PolicyRevoked));

    assert_eq!(in_contract_balance(&s, &s.owner, &s.token), 990);

}

// ───────────────────── 7. Allowlist on/off ─────────────────────

#[test]

fn test_whitelist_on_off() {

    let s = setup();

    deposit(&s, &s.owner, &s.token, 1_000);

    let stranger = Address::generate(&s.env);

    // On: addresses not in the allowlist are rejected

    // (if an allowlist-add API exists, add s.recipient here and verify the success case)

    set_policy_full(

        &s, &s.owner, &s.agent, &s.token,

        PER_TX, PERIOD_LIMIT, DAY, START_TS + 30 * DAY,

        true,

    );

    assert!(!s.client.is_recipient_allowed(&s.owner, &s.agent, &stranger));

    assert_eq!(try_pay(&s, &stranger, 10), Err(Error::RecipientNotAllowed));

    assert_eq!(s.token_client.balance(&stranger), 0);

    assert_eq!(in_contract_balance(&s, &s.owner, &s.token), 1_000);

    // Off: allowed to anyone

    set_policy_full(

        &s, &s.owner, &s.agent, &s.token,

        PER_TX, PERIOD_LIMIT, DAY, START_TS + 30 * DAY,

        false,

    );

    assert_eq!(try_pay(&s, &stranger, 10), Ok(()));

    assert_eq!(s.token_client.balance(&stranger), 10);

}

// ───────────────────── 8. Insufficient balance ─────────────────────

#[test]

fn test_pay_insufficient_balance() {

    let s = setup();

    deposit(&s, &s.owner, &s.token, 50);

    set_default_policy(&s);

    // Within the limit (100) but exceeds the balance (50)

    assert_eq!(try_pay(&s, &s.recipient, 80), Err(Error::InsufficientBalance));

    assert_eq!(in_contract_balance(&s, &s.owner, &s.token), 50);

    assert_eq!(spent(&s), 0);

    assert_eq!(try_pay(&s, &s.recipient, 50), Ok(()));

    assert_eq!(in_contract_balance(&s, &s.owner, &s.token), 0);

}

// ───────────────────── 9. Zero or negative amount ─────────────────────

#[test]

fn test_invalid_amount() {

    let s = setup();

    deposit(&s, &s.owner, &s.token, 1_000);

    set_default_policy(&s);

    assert_eq!(try_pay(&s, &s.recipient, 0), Err(Error::InvalidAmount));

    assert_eq!(try_pay(&s, &s.recipient, -5), Err(Error::InvalidAmount));

    // deposit / withdraw also reject zero or negative amounts

    assert_eq!(

        s.client.try_deposit(&s.owner, &s.token, &0),

        Err(Ok(Error::InvalidAmount))

    );

    assert_eq!(

        s.client.try_withdraw(&s.owner, &s.token, &-1),

        Err(Ok(Error::InvalidAmount))

    );

    assert_eq!(in_contract_balance(&s, &s.owner, &s.token), 1_000);

}

// ───────────────────── 10. Payment with a different token ─────────────────────

// Since pay does not take a token as an argument, verify that payments are always

// made only in the policy's token and the other token (token2) balance is never used

#[test]

fn test_token_mismatch() {

    let s = setup();

    let admin2 = Address::generate(&s.env);

    let (token2, token2_client, token2_admin) = create_token(&s.env, &admin2);

    token2_admin.mint(&s.owner, &MINT);

    deposit(&s, &s.owner, &s.token, 1_000);

    deposit(&s, &s.owner, &token2, 1_000);

    set_default_policy(&s); // policy is bound to token(1) only

    assert_eq!(s.client.get_policy(&s.owner, &s.agent).token, s.token);

    assert_eq!(try_pay(&s, &s.recipient, 10), Ok(()));

    // Deducted from token(1) only

    assert_eq!(in_contract_balance(&s, &s.owner, &s.token), 990);

    assert_eq!(s.token_client.balance(&s.recipient), 10);

    // token2 unchanged

    assert_eq!(in_contract_balance(&s, &s.owner, &token2), 1_000);

    assert_eq!(token2_client.balance(&s.recipient), 0);

    assert_eq!(token2_client.balance(&s.contract_id), 1_000);

}

// ───────────────────── 11. Approval attempt by a non-owner ─────────────────────

#[test]

fn test_approve_by_non_owner_fails() {

    let s = setup();

    deposit(&s, &s.owner, &s.token, 1_000);

    set_default_policy(&s);

    let req_id = request(&s, 500);

    // Provide only the stranger's signature (mock_all_auths disabled)

    let stranger = Address::generate(&s.env);

    let res = s

        .client

        .mock_auths(&[MockAuth {

            address: &stranger,

            invoke: &MockAuthInvoke {

                contract: &s.contract_id,

                fn_name: "approve_request",

                args: (&stranger, &req_id).into_val(&s.env),

                sub_invokes: &[],

            },

        }])

        .try_approve_request(&stranger, &req_id);

    // Depending on the implementation: Err(Ok(Error::Unauthorized)) or auth failure (Err(Err(_)))

    assert!(res.is_err(), "non-owner approval must fail");

    if let Err(Ok(e)) = res {

        assert_eq!(e, Error::Unauthorized);

    }

    // State unchanged: no transfer, request is still pending → owner can approve

    assert_eq!(s.token_client.balance(&s.recipient), 0);

    assert_eq!(in_contract_balance(&s, &s.owner, &s.token), 1_000);

    s.env.mock_all_auths();

    s.client.approve_request(&s.owner, &req_id);

    assert_eq!(s.token_client.balance(&s.recipient), 500);

}

// ───────────────────── 12. Approve / reject / duplicate approval ─────────────────────

#[test]

fn test_request_approve_executes_transfer() {

    let s = setup();

    deposit(&s, &s.owner, &s.token, 1_000);

    set_default_policy(&s);

    // Amount exceeds the per-transaction limit (100) → approval request flow

    let req_id = request(&s, 500);

    assert_eq!(s.token_client.balance(&s.recipient), 0);

    s.client.approve_request(&s.owner, &req_id);

    assert_eq!(s.token_client.balance(&s.recipient), 500);

    assert_eq!(in_contract_balance(&s, &s.owner, &s.token), 500);

    assert_eq!(s.token_client.balance(&s.contract_id), 500);

    // Duplicate approval

    assert_eq!(

        s.client.try_approve_request(&s.owner, &req_id),

        Err(Ok(Error::RequestNotPending))

    );

    assert_eq!(s.token_client.balance(&s.recipient), 500);

}

#[test]

fn test_request_reject() {

    let s = setup();

    deposit(&s, &s.owner, &s.token, 1_000);

    set_default_policy(&s);

    let req_id = request(&s, 500);

    s.client.reject_request(&s.owner, &req_id);

    assert_eq!(s.token_client.balance(&s.recipient), 0);

    assert_eq!(in_contract_balance(&s, &s.owner, &s.token), 1_000);

    // A rejected request cannot be approved or rejected again

    assert_eq!(

        s.client.try_approve_request(&s.owner, &req_id),

        Err(Ok(Error::RequestNotPending))

    );

    assert_eq!(

        s.client.try_reject_request(&s.owner, &req_id),

        Err(Ok(Error::RequestNotPending))

    );

}

#[test]

fn test_multiple_requests_independent_ids() {

    let s = setup();

    deposit(&s, &s.owner, &s.token, 1_000);

    set_default_policy(&s);

    let r1 = request(&s, 200);

    let r2 = request(&s, 300);

    assert_ne!(r1, r2);

    s.client.reject_request(&s.owner, &r1);

    s.client.approve_request(&s.owner, &r2);

    assert_eq!(s.token_client.balance(&s.recipient), 300);

    assert_eq!(in_contract_balance(&s, &s.owner, &s.token), 700);

}

// ───────────────────── 13. Withdraw exceeding balance ─────────────────────

#[test]

fn test_withdraw_exceeds_balance() {

    let s = setup();

    deposit(&s, &s.owner, &s.token, 1_000);

    assert_eq!(

        s.client.try_withdraw(&s.owner, &s.token, &1_001),

        Err(Ok(Error::InsufficientBalance))

    );

    assert_eq!(in_contract_balance(&s, &s.owner, &s.token), 1_000);

    s.client.withdraw(&s.owner, &s.token, &400);

    assert_eq!(in_contract_balance(&s, &s.owner, &s.token), 600);

    assert_eq!(s.token_client.balance(&s.owner), MINT - 600);

    assert_eq!(s.token_client.balance(&s.contract_id), 600);

}

// ───────────────────── 14. Balance isolation between owners ─────────────────────

#[test]

fn test_owner_balance_isolation() {

    let s = setup();

    let owner_b = Address::generate(&s.env);

    let agent_b = Address::generate(&s.env);

    StellarAssetClient::new(&s.env, &s.token).mint(&owner_b, &MINT);

    deposit(&s, &s.owner, &s.token, 100);

    deposit(&s, &owner_b, &s.token, 1_000);

    assert_eq!(s.token_client.balance(&s.contract_id), 1_100);

    // A: withdraw exceeding balance → rejected even though the contract holds B's funds

    assert_eq!(

        s.client.try_withdraw(&s.owner, &s.token, &101),

        Err(Ok(Error::InsufficientBalance))

    );

    // A's agent: payment exceeding A's balance is rejected (cannot use B's balance)

    set_policy_full(

        &s, &s.owner, &s.agent, &s.token,

        500, 1_000, DAY, START_TS + 30 * DAY, false,

    );

    assert_eq!(try_pay(&s, &s.recipient, 200), Err(Error::InsufficientBalance));

    // A's payments/withdrawals do not affect B

    pay(&s, &s.recipient, 60);

    s.client.withdraw(&s.owner, &s.token, &40);

    assert_eq!(in_contract_balance(&s, &s.owner, &s.token), 0);

    assert_eq!(in_contract_balance(&s, &owner_b, &s.token), 1_000);

    // A's agent has no policy from B, so it cannot pay with B's funds

    set_policy_full(

        &s, &owner_b, &agent_b, &s.token,

        PER_TX, PERIOD_LIMIT, DAY, START_TS + 30 * DAY, false,

    );

    let res = s

        .client

        .try_pay(&s.agent, &owner_b, &s.recipient, &10, &memo(&s));

    assert!(res.is_err());

    assert_eq!(in_contract_balance(&s, &owner_b, &s.token), 1_000);

    // B's agent works normally

    s.client.pay(&agent_b, &owner_b, &s.recipient, &100, &memo(&s));

    assert_eq!(in_contract_balance(&s, &owner_b, &s.token), 900);

    assert_eq!(in_contract_balance(&s, &s.owner, &s.token), 0);

}

// ───────────────────── 15. remaining() ─────────────────────

#[test]

fn test_remaining_is_min_of_period_per_tx_balance() {

    let s = setup();

    deposit(&s, &s.owner, &s.token, 1_000);

    set_default_policy(&s); // per_tx 100, period 250

    // Balance 1000, period remaining 250, per_tx 100 → 100

    assert_eq!(s.client.remaining(&s.owner, &s.agent), 100);

    // spent 200 → period remaining 50 → 50

    pay(&s, &s.recipient, 100);

    pay(&s, &s.recipient, 100);

    assert_eq!(s.client.remaining(&s.owner, &s.agent), 50);

    // Period reset → back to per_tx 100

    s.env.ledger().set_timestamp(START_TS + DAY + 1);

    assert_eq!(s.client.remaining(&s.owner, &s.agent), 100);

    // Reduce balance to 30 (800 - 770) → 30

    s.client.withdraw(&s.owner, &s.token, &770);

    assert_eq!(in_contract_balance(&s, &s.owner, &s.token), 30);

    assert_eq!(s.client.remaining(&s.owner, &s.agent), 30);

}

#[test]

fn test_remaining_zero_when_revoked_or_expired() {

    let s = setup();

    deposit(&s, &s.owner, &s.token, 1_000);

    set_policy_full(

        &s, &s.owner, &s.agent, &s.token,

        PER_TX, PERIOD_LIMIT, DAY, START_TS + 100, false,

    );

    assert_eq!(s.client.remaining(&s.owner, &s.agent), 100);

    s.env.ledger().set_timestamp(START_TS + 101);

    assert_eq!(s.client.remaining(&s.owner, &s.agent), 0);

    s.env.ledger().set_timestamp(START_TS);

    s.client.revoke(&s.owner, &s.agent);

    assert_eq!(s.client.remaining(&s.owner, &s.agent), 0);

}


// ───────────────────── 16. Pending requests survive revocation (disclosed) ─────────────────────

// Pins the documented boundary: revoke blocks NEW agent pay/request calls,
// but already-pending requests stay owner-controlled (approve or reject),
// and an approval settles only that exact payment without touching the
// autonomous budget or the policy limits.

#[test]

fn test_pending_requests_survive_revocation_owner_controlled() {

    let s = setup();

    deposit(&s, &s.owner, &s.token, 1_000);

    set_default_policy(&s); // per_tx 100, period 250

    pay(&s, &s.recipient, 50); // autonomous spend = 50, vault = 950

    let r1 = request(&s, 200);

    let r2 = request(&s, 300);

    s.client.revoke(&s.owner, &s.agent);

    // New agent calls are blocked after revocation.

    assert_eq!(try_pay(&s, &s.recipient, 50), Err(Error::PolicyRevoked));

    assert_eq!(

        s.client

            .try_request_approval(&s.agent, &s.owner, &s.recipient, &200, &memo(&s)),

        Err(Ok(Error::PolicyRevoked))

    );

    // The owner can still settle one pending request exactly as recorded...

    s.client.approve_request(&s.owner, &r1);

    assert_eq!(s.token_client.balance(&s.recipient), 250); // 50 + 200

    assert_eq!(in_contract_balance(&s, &s.owner, &s.token), 750);

    assert_eq!(s.client.get_request(&r1).status, RequestStatus::Approved);

    // ...and reject the other, moving nothing.

    s.client.reject_request(&s.owner, &r2);

    assert_eq!(s.token_client.balance(&s.recipient), 250);

    assert_eq!(in_contract_balance(&s, &s.owner, &s.token), 750);

    assert_eq!(s.client.get_request(&r2).status, RequestStatus::Rejected);

    // Approval did not consume autonomous budget or change policy limits.

    assert_eq!(spent(&s), 50);

    let policy = s.client.get_policy(&s.owner, &s.agent);

    assert_eq!(policy.per_tx_limit, PER_TX);

    assert_eq!(policy.period_limit, PERIOD_LIMIT);

    assert!(!policy.active);

}

// ───────────────────── 17. Pending request survives policy expiry (disclosed) ─────────────────────

// Same boundary at expiry: new requests fail with PolicyExpired, but a
// request recorded while the policy was active can still be settled by the
// owner. There is no approval deadline in this version.

#[test]

fn test_pending_request_survives_policy_expiry_owner_controlled() {

    let s = setup();

    deposit(&s, &s.owner, &s.token, 1_000);

    // Period window (1 day) stays open; only the policy expiry passes.

    set_policy_full(

        &s, &s.owner, &s.agent, &s.token,

        PER_TX, PERIOD_LIMIT, DAY,

        START_TS + 100, // expires after 100 seconds

        false,

    );

    pay(&s, &s.recipient, 50); // autonomous spend = 50, vault = 950

    let req_id = request(&s, 200);

    s.env.ledger().set_timestamp(START_TS + 101);

    // New agent calls are blocked after expiry.

    assert_eq!(try_pay(&s, &s.recipient, 50), Err(Error::PolicyExpired));

    assert_eq!(

        s.client

            .try_request_approval(&s.agent, &s.owner, &s.recipient, &200, &memo(&s)),

        Err(Ok(Error::PolicyExpired))

    );

    // The owner can still settle the earlier pending request exactly.

    s.client.approve_request(&s.owner, &req_id);

    assert_eq!(s.token_client.balance(&s.recipient), 250); // 50 + 200

    assert_eq!(in_contract_balance(&s, &s.owner, &s.token), 750);

    assert_eq!(s.client.get_request(&req_id).status, RequestStatus::Approved);

    // Autonomous budget untouched by the approval.

    assert_eq!(spent(&s), 50);

}
