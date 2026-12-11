
#![no_std]

use soroban_sdk::{

    contract, contracterror, contractevent, contractimpl, contracttype, token, Address, Env,

    IntoVal, String, Val,

};

// ---------------------------------------------------------------------------

// Constants

// ---------------------------------------------------------------------------

/// Contract version (M2)

const CONTRACT_VERSION: u32 = 2;

/// 1 ledger ≈ 5 seconds → 1 day ≈ 17,280 ledgers

const DAY_IN_LEDGERS: u32 = 17_280;

const INSTANCE_BUMP: u32 = 30 * DAY_IN_LEDGERS;

const INSTANCE_THRESHOLD: u32 = INSTANCE_BUMP - DAY_IN_LEDGERS;

const PERSISTENT_BUMP: u32 = 60 * DAY_IN_LEDGERS;

const PERSISTENT_THRESHOLD: u32 = PERSISTENT_BUMP - DAY_IN_LEDGERS;

// ---------------------------------------------------------------------------

// Types

// ---------------------------------------------------------------------------

#[contracttype]

#[derive(Clone, Debug, Eq, PartialEq)]

pub struct Policy {

    pub token: Address,

    pub per_tx_limit: i128,

    pub period_limit: i128,

    pub period_secs: u64,

    pub expires_at: u64,

    pub allowlist_enabled: bool,

    pub active: bool,

}

#[contracttype]

#[derive(Clone, Copy, Debug, Eq, PartialEq)]

pub enum RequestStatus {

    Pending,

    Approved,

    Rejected,

}

#[contracttype]

#[derive(Clone, Debug, Eq, PartialEq)]

pub struct Request {

    pub owner: Address,

    pub agent: Address,

    pub token: Address,

    pub recipient: Address,

    pub amount: i128,

    pub memo: String,

    pub status: RequestStatus,

    pub created_at: u64,

}

#[contracttype]

#[derive(Clone, Debug, Eq, PartialEq)]

pub struct SpendWindow {

    pub window_start: u64,

    pub spent: i128,

}

#[contracttype]

#[derive(Clone, Debug, Eq, PartialEq)]

pub enum DataKey {

    /// Instance

    Admin,

    /// Instance

    NextReqId,

    /// Persistent: (owner, token)

    Balance(Address, Address),

    /// Persistent: (owner, agent)

    Policy(Address, Address),

    /// Persistent: (owner, agent)

    Spent(Address, Address),

    /// Persistent: (owner, agent, recipient)

    Allow(Address, Address, Address),

    /// Persistent: request id

    Request(u64),

}

#[contracterror]

#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]

#[repr(u32)]

pub enum Error {

    NotInitialized = 1,

    PolicyNotFound = 2,

    PolicyRevoked = 3,

    PolicyExpired = 4,

    TokenMismatch = 5,

    InvalidAmount = 6,

    ExceedsPerTx = 7,

    ExceedsPeriod = 8,

    RecipientNotAllowed = 9,

    InsufficientBalance = 10,

    RequestNotFound = 11,

    RequestNotPending = 12,

    Unauthorized = 13,

    AlreadyInitialized = 14,

}

// ---------------------------------------------------------------------------

// Events

// ---------------------------------------------------------------------------

#[contractevent(topics = ["deposit"])]

#[derive(Clone, Debug, Eq, PartialEq)]

pub struct DepositEvent {

    #[topic]

    pub owner: Address,

    #[topic]

    pub token: Address,

    pub amount: i128,

    pub balance: i128,

}

#[contractevent(topics = ["withdraw"])]

#[derive(Clone, Debug, Eq, PartialEq)]

pub struct WithdrawEvent {

    #[topic]

    pub owner: Address,

    #[topic]

    pub token: Address,

    pub amount: i128,

    pub balance: i128,

}

#[contractevent(topics = ["policy_set"])]

#[derive(Clone, Debug, Eq, PartialEq)]

pub struct PolicySetEvent {

    #[topic]

    pub owner: Address,

    #[topic]

    pub agent: Address,

    pub policy: Policy,

}

#[contractevent(topics = ["revoked"])]

#[derive(Clone, Debug, Eq, PartialEq)]

pub struct RevokedEvent {

    #[topic]

    pub owner: Address,

    #[topic]

    pub agent: Address,

}

#[contractevent(topics = ["paid"])]

#[derive(Clone, Debug, Eq, PartialEq)]

pub struct PaidEvent {

    #[topic]

    pub owner: Address,

    #[topic]

    pub agent: Address,

    pub recipient: Address,

    pub token: Address,

    pub amount: i128,

    pub memo: String,

}

#[contractevent(topics = ["req_new"])]

#[derive(Clone, Debug, Eq, PartialEq)]

pub struct ReqNewEvent {

    #[topic]

    pub owner: Address,

    #[topic]

    pub agent: Address,

    pub id: u64,

    pub recipient: Address,

    pub token: Address,

    pub amount: i128,

    pub memo: String,

}

#[contractevent(topics = ["req_ok"])]

#[derive(Clone, Debug, Eq, PartialEq)]

pub struct ReqOkEvent {

    #[topic]

    pub owner: Address,

    #[topic]

    pub agent: Address,

    pub id: u64,

    pub recipient: Address,

    pub amount: i128,

}

#[contractevent(topics = ["req_no"])]

#[derive(Clone, Debug, Eq, PartialEq)]

pub struct ReqNoEvent {

    #[topic]

    pub owner: Address,

    #[topic]

    pub agent: Address,

    pub id: u64,

}

// ---------------------------------------------------------------------------

// Internal helpers

// ---------------------------------------------------------------------------

fn require_init(env: &Env) -> Result<(), Error> {

    if !env.storage().instance().has(&DataKey::Admin) {

        return Err(Error::NotInitialized);

    }

    Ok(())

}

fn bump_instance(env: &Env) {

    env.storage()

        .instance()

        .extend_ttl(INSTANCE_THRESHOLD, INSTANCE_BUMP);

}

/// Persistent write + TTL extension

fn put<V: IntoVal<Env, Val>>(env: &Env, key: &DataKey, val: &V) {

    let st = env.storage().persistent();

    st.set(key, val);

    st.extend_ttl(key, PERSISTENT_THRESHOLD, PERSISTENT_BUMP);

}

fn read_balance(env: &Env, owner: &Address, token: &Address) -> i128 {

    env.storage()

        .persistent()

        .get::<DataKey, i128>(&DataKey::Balance(owner.clone(), token.clone()))

        .unwrap_or(0)

}

fn write_balance(env: &Env, owner: &Address, token: &Address, amount: i128) {

    put(

        env,

        &DataKey::Balance(owner.clone(), token.clone()),

        &amount,

    );

}

fn read_policy(env: &Env, owner: &Address, agent: &Address) -> Result<Policy, Error> {

    env.storage()

        .persistent()

        .get::<DataKey, Policy>(&DataKey::Policy(owner.clone(), agent.clone()))

        .ok_or(Error::PolicyNotFound)

}

/// Checks in order: policy exists → active → not expired

fn load_usable_policy(env: &Env, owner: &Address, agent: &Address) -> Result<Policy, Error> {

    let policy = read_policy(env, owner, agent)?;

    if !policy.active {

        return Err(Error::PolicyRevoked);

    }

    if env.ledger().timestamp() >= policy.expires_at {

        return Err(Error::PolicyExpired);

    }

    Ok(policy)

}

/// Reads the stored window; if the period has elapsed, returns a reset window (does not persist it)

fn effective_window(env: &Env, owner: &Address, agent: &Address, policy: &Policy) -> SpendWindow {

    let now = env.ledger().timestamp();

    let stored = env

        .storage()

        .persistent()

        .get::<DataKey, SpendWindow>(&DataKey::Spent(owner.clone(), agent.clone()));

    match stored {

        None => SpendWindow {

            window_start: now,

            spent: 0,

        },

        Some(w) => {

            let end = w.window_start.saturating_add(policy.period_secs);

            if now >= end {

                SpendWindow {

                    window_start: now,

                    spent: 0,

                }

            } else {

                w

            }

        }

    }

}

fn is_allowed(env: &Env, owner: &Address, agent: &Address, recipient: &Address) -> bool {

    env.storage()

        .persistent()

        .get::<DataKey, bool>(&DataKey::Allow(

            owner.clone(),

            agent.clone(),

            recipient.clone(),

        ))

        .unwrap_or(false)

}

// ---------------------------------------------------------------------------

// Contract

// ---------------------------------------------------------------------------

#[contract]

pub struct AgentLeash;

#[contractimpl]

impl AgentLeash {

    // ----------------------------------------------------------------- Admin

    /// One-time initialization (used instead of a constructor)

    pub fn init(env: Env, admin: Address) -> Result<(), Error> {

        if env.storage().instance().has(&DataKey::Admin) {

            return Err(Error::AlreadyInitialized);

        }

        admin.require_auth();

        env.storage().instance().set(&DataKey::Admin, &admin);

        env.storage().instance().set(&DataKey::NextReqId, &1u64);

        bump_instance(&env);

        Ok(())

    }

    pub fn version(_env: Env) -> u32 {

        CONTRACT_VERSION

    }

    // ----------------------------------------------------------------- Owner: funds

    /// Owner → contract deposit. Credited to the internal ledger (Balance).

    pub fn deposit(env: Env, owner: Address, token: Address, amount: i128) -> Result<i128, Error> {

        owner.require_auth();

        require_init(&env)?;

        if amount <= 0 {

            return Err(Error::InvalidAmount);

        }

        let new_balance = read_balance(&env, &owner, &token)

            .checked_add(amount)

            .ok_or(Error::InvalidAmount)?;

        // Actual token transfer (the entire transaction rolls back on failure)

        let client = token::Client::new(&env, &token);

        client.transfer(&owner, &env.current_contract_address(), &amount);

        write_balance(&env, &owner, &token, new_balance);

        bump_instance(&env);

        DepositEvent {

            owner,

            token,

            amount,

            balance: new_balance,

        }

        .publish(&env);

        Ok(new_balance)

    }

    /// Contract → Owner withdrawal. Follows CEI (Checks-Effects-Interactions) order.

    pub fn withdraw(env: Env, owner: Address, token: Address, amount: i128) -> Result<i128, Error> {

        owner.require_auth();

        require_init(&env)?;

        if amount <= 0 {

            return Err(Error::InvalidAmount);

        }

        let balance = read_balance(&env, &owner, &token);

        if balance < amount {

            return Err(Error::InsufficientBalance);

        }

        let new_balance = balance.checked_sub(amount).ok_or(Error::InvalidAmount)?;

        // effects

        write_balance(&env, &owner, &token, new_balance);

        bump_instance(&env);

        // interactions

        let client = token::Client::new(&env, &token);

        client.transfer(&env.current_contract_address(), &owner, &amount);

        WithdrawEvent {

            owner,

            token,

            amount,

            balance: new_balance,

        }

        .publish(&env);

        Ok(new_balance)

    }

    // ----------------------------------------------------------------- Owner: policy

    pub fn set_policy(env: Env, owner: Address, agent: Address, policy: Policy) -> Result<(), Error> {

        owner.require_auth();

        require_init(&env)?;

        if policy.per_tx_limit <= 0

            || policy.period_limit <= 0

            || policy.per_tx_limit > policy.period_limit

            || policy.period_secs == 0

        {

            return Err(Error::InvalidAmount);

        }

        if policy.expires_at <= env.ledger().timestamp() {

            return Err(Error::PolicyExpired);

        }

        put(

            &env,

            &DataKey::Policy(owner.clone(), agent.clone()),

            &policy,

        );

        bump_instance(&env);

        PolicySetEvent {

            owner,

            agent,

            policy,

        }

        .publish(&env);

        Ok(())

    }

    /// Deactivates the policy (the record is retained)

    pub fn revoke(env: Env, owner: Address, agent: Address) -> Result<(), Error> {

        owner.require_auth();

        require_init(&env)?;

        let mut policy = read_policy(&env, &owner, &agent)?;

        policy.active = false;

        put(

            &env,

            &DataKey::Policy(owner.clone(), agent.clone()),

            &policy,

        );

        bump_instance(&env);

        RevokedEvent { owner, agent }.publish(&env);

        Ok(())

    }

    pub fn set_recipient(

        env: Env,

        owner: Address,

        agent: Address,

        recipient: Address,

        allowed: bool,

    ) -> Result<(), Error> {

        owner.require_auth();

        require_init(&env)?;

        let key = DataKey::Allow(owner, agent, recipient);

        if allowed {

            put(&env, &key, &true);

        } else {

            env.storage().persistent().remove(&key);

        }

        bump_instance(&env);

        Ok(())

    }

    // ----------------------------------------------------------------- Owner: approval handling

    pub fn approve_request(env: Env, owner: Address, request_id: u64) -> Result<(), Error> {

        owner.require_auth();

        require_init(&env)?;

        let key = DataKey::Request(request_id);

        let mut req = env

            .storage()

            .persistent()

            .get::<DataKey, Request>(&key)

            .ok_or(Error::RequestNotFound)?;

        if req.owner != owner {

            return Err(Error::Unauthorized);

        }

        if req.status != RequestStatus::Pending {

            return Err(Error::RequestNotPending);

        }

        // Reject if the policy token has changed since the request was created

        let policy = read_policy(&env, &owner, &req.agent)?;

        if policy.token != req.token {

            return Err(Error::TokenMismatch);

        }

        let balance = read_balance(&env, &owner, &req.token);

        if balance < req.amount {

            return Err(Error::InsufficientBalance);

        }

        let new_balance = balance

            .checked_sub(req.amount)

            .ok_or(Error::InvalidAmount)?;

        // effects

        write_balance(&env, &owner, &req.token, new_balance);

        req.status = RequestStatus::Approved;

        put(&env, &key, &req);

        bump_instance(&env);

        // interactions

        let client = token::Client::new(&env, &req.token);

        client.transfer(&env.current_contract_address(), &req.recipient, &req.amount);

        ReqOkEvent {

            owner,

            agent: req.agent.clone(),

            id: request_id,

            recipient: req.recipient.clone(),

            amount: req.amount,

        }

        .publish(&env);

        Ok(())

    }

    pub fn reject_request(env: Env, owner: Address, request_id: u64) -> Result<(), Error> {

        owner.require_auth();

        require_init(&env)?;

        let key = DataKey::Request(request_id);

        let mut req = env

            .storage()

            .persistent()

            .get::<DataKey, Request>(&key)

            .ok_or(Error::RequestNotFound)?;

        if req.owner != owner {

            return Err(Error::Unauthorized);

        }

        if req.status != RequestStatus::Pending {

            return Err(Error::RequestNotPending);

        }

        req.status = RequestStatus::Rejected;

        put(&env, &key, &req);

        bump_instance(&env);

        ReqNoEvent {

            owner,

            agent: req.agent.clone(),

            id: request_id,

        }

        .publish(&env);

        Ok(())

    }

    // ----------------------------------------------------------------- Agent

    /// Immediate payment within the policy limits.

    /// Order: auth → policy exists/active → expiry → token → amount/per_tx → allowlist

    ///        → window reset → period → balance → effects → transfer

    pub fn pay(

        env: Env,

        agent: Address,

        owner: Address,

        recipient: Address,

        amount: i128,

        memo: String,

    ) -> Result<(), Error> {

        // 1. Authentication

        agent.require_auth();

        require_init(&env)?;

        // 2-3. Policy exists/active, expiry

        let policy = load_usable_policy(&env, &owner, &agent)?;

        // 4. Token: pay has no token argument, so it is fixed to the policy token

        let token_addr = policy.token.clone();

        // 5. Amount / per-transaction limit

        if amount <= 0 {

            return Err(Error::InvalidAmount);

        }

        if amount > policy.per_tx_limit {

            return Err(Error::ExceedsPerTx);

        }

        // 6. Allowlist

        if policy.allowlist_enabled && !is_allowed(&env, &owner, &agent, &recipient) {

            return Err(Error::RecipientNotAllowed);

        }

        // 7. Period window reset

        let mut window = effective_window(&env, &owner, &agent, &policy);

        // 8. Period limit

        let new_spent = window

            .spent

            .checked_add(amount)

            .ok_or(Error::InvalidAmount)?;

        if new_spent > policy.period_limit {

            return Err(Error::ExceedsPeriod);

        }

        // 9. Owner balance

        let balance = read_balance(&env, &owner, &token_addr);

        if balance < amount {

            return Err(Error::InsufficientBalance);

        }

        let new_balance = balance.checked_sub(amount).ok_or(Error::InvalidAmount)?;

        // 10. effects

        window.spent = new_spent;

        put(&env, &DataKey::Spent(owner.clone(), agent.clone()), &window);

        write_balance(&env, &owner, &token_addr, new_balance);

        bump_instance(&env);

        // 11. interactions

        let client = token::Client::new(&env, &token_addr);

        client.transfer(&env.current_contract_address(), &recipient, &amount);

        PaidEvent {

            owner,

            agent,

            recipient,

            token: token_addr,

            amount,

            memo,

        }

        .publish(&env);

        Ok(())

    }

    /// Creates a payment request that requires Owner approval (e.g., when limits are exceeded). Returns the request ID.

    pub fn request_approval(

        env: Env,

        agent: Address,

        owner: Address,

        recipient: Address,

        amount: i128,

        memo: String,

    ) -> Result<u64, Error> {

        agent.require_auth();

        require_init(&env)?;

        let policy = load_usable_policy(&env, &owner, &agent)?;

        if amount <= 0 {

            return Err(Error::InvalidAmount);

        }

        let id: u64 = env

            .storage()

            .instance()

            .get(&DataKey::NextReqId)

            .unwrap_or(1u64);

        let next = id.checked_add(1).ok_or(Error::InvalidAmount)?;

        let req = Request {

            owner: owner.clone(),

            agent: agent.clone(),

            token: policy.token.clone(),

            recipient: recipient.clone(),

            amount,

            memo: memo.clone(),

            status: RequestStatus::Pending,

            created_at: env.ledger().timestamp(),

        };

        put(&env, &DataKey::Request(id), &req);

        env.storage().instance().set(&DataKey::NextReqId, &next);

        bump_instance(&env);

        ReqNewEvent {

            owner,

            agent,

            id,

            recipient,

            token: policy.token,

            amount,

            memo,

        }

        .publish(&env);

        Ok(id)

    }

    // ----------------------------------------------------------------- Queries

    pub fn get_balance(env: Env, owner: Address, token: Address) -> i128 {

        read_balance(&env, &owner, &token)

    }

    pub fn get_policy(env: Env, owner: Address, agent: Address) -> Result<Policy, Error> {

        read_policy(&env, &owner, &agent)

    }

    /// Current spend, with window expiry taken into account

    pub fn get_spent(env: Env, owner: Address, agent: Address) -> Result<SpendWindow, Error> {

        let policy = read_policy(&env, &owner, &agent)?;

        Ok(effective_window(&env, &owner, &agent, &policy))

    }

    /// Maximum amount payable in a single payment right now = min(period remaining, per-tx limit, Owner balance).

    /// Returns 0 if the policy is inactive or expired.

    pub fn remaining(env: Env, owner: Address, agent: Address) -> Result<i128, Error> {

        let policy = read_policy(&env, &owner, &agent)?;

        if !policy.active || env.ledger().timestamp() >= policy.expires_at {

            return Ok(0);

        }

        let window = effective_window(&env, &owner, &agent, &policy);

        let period_left = policy

            .period_limit

            .checked_sub(window.spent)

            .unwrap_or(0)

            .max(0);

        let balance = read_balance(&env, &owner, &policy.token);

        Ok(period_left.min(policy.per_tx_limit).min(balance).max(0))

    }

    pub fn get_request(env: Env, request_id: u64) -> Result<Request, Error> {

        env.storage()

            .persistent()

            .get::<DataKey, Request>(&DataKey::Request(request_id))

            .ok_or(Error::RequestNotFound)

    }

    pub fn is_recipient_allowed(env: Env, owner: Address, agent: Address, recipient: Address) -> bool {

        is_allowed(&env, &owner, &agent, &recipient)

    }

}

#[cfg(test)]

mod test;

