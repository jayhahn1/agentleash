#![no_std]

use soroban_sdk::{
    contract, contractclient, contracterror, contractevent, contractimpl, contracttype,
    Address, Env, String, Vec,
};

#[contracttype]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TaskStatus {
    Open,
    Settled,
    Cancelled,
}

#[contracttype]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Task {
    pub owner: Address,
    pub vault: Address,
    pub token: Address,
    pub workers: Vec<Address>,
    pub vendors: Vec<Address>,
    pub max_amount: i128,
    pub deadline: u64,
    pub status: TaskStatus,
    pub winner: Option<Address>,
    pub recipient: Option<Address>,
    pub amount: i128,
}

#[contracttype]
enum DataKey {
    Task(Address, u64),
}

#[contracterror]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Error {
    TaskNotFound = 1,
    TaskAlreadyExists = 2,
    TaskAlreadySettled = 3,
    TaskCancelled = 4,
    TaskExpired = 5,
    WorkerNotAuthorized = 6,
    RecipientNotAllowed = 7,
    InvalidAmount = 8,
    ExceedsTaskMax = 9,
    InvalidTask = 10,
    TokenMismatch = 11,
    VaultRejected = 12,
    PaymentNotVerified = 13,
    VaultPolicyNotFound = 14,
    VaultPolicyRevoked = 15,
    VaultPolicyExpired = 16,
    VaultLimitExceeded = 17,
    VaultInsufficientBalance = 18,
    VaultRecipientNotAllowed = 19,
    MemoTooLong = 20,
}

#[contracttype]
#[derive(Clone)]
pub struct Policy {
    pub token: Address,
    pub per_tx_limit: i128,
    pub period_limit: i128,
    pub period_secs: u64,
    pub expires_at: u64,
    pub allowlist_enabled: bool,
    pub active: bool,
}

#[contracterror]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum VaultError {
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

#[contractclient(name = "VaultClient")]
pub trait Vault {
    fn get_policy(env: Env, owner: Address, agent: Address) -> Result<Policy, VaultError>;
    fn pay(
        env: Env,
        agent: Address,
        owner: Address,
        recipient: Address,
        amount: i128,
        memo: String,
    ) -> Result<(), VaultError>;
}

#[contractclient(name = "TokenClient")]
pub trait Token {
    fn balance(env: Env, id: Address) -> i128;
}

fn map_vault_error(error: VaultError) -> Error {
    match error {
        VaultError::PolicyNotFound => Error::VaultPolicyNotFound,
        VaultError::PolicyRevoked => Error::VaultPolicyRevoked,
        VaultError::PolicyExpired => Error::VaultPolicyExpired,
        VaultError::ExceedsPerTx | VaultError::ExceedsPeriod => Error::VaultLimitExceeded,
        VaultError::InsufficientBalance => Error::VaultInsufficientBalance,
        VaultError::RecipientNotAllowed => Error::VaultRecipientNotAllowed,
        _ => Error::VaultRejected,
    }
}

const MAX_WORKERS: u32 = 32;
const MAX_VENDORS: u32 = 32;
// Matches the ~60-day persistent-storage TTL extension in save(), so an
// Open task cannot archive before its own deadline.
const MAX_TASK_SECS: u64 = 59 * 86_400;

fn has_duplicates(addresses: &Vec<Address>) -> bool {
    for i in 0..addresses.len() {
        for j in (i + 1)..addresses.len() {
            if addresses.get(i) == addresses.get(j) {
                return true;
            }
        }
    }
    false
}

#[contractevent(topics = ["task_created"])]
pub struct TaskCreated {
    #[topic]
    pub owner: Address,
    pub task_id: u64,
}

#[contractevent(topics = ["task_settled"])]
pub struct TaskSettled {
    #[topic]
    pub owner: Address,
    pub task_id: u64,
    pub winner: Address,
    pub recipient: Address,
    pub amount: i128,
}

#[contractevent(topics = ["task_cancelled"])]
pub struct TaskCancelled {
    #[topic]
    pub owner: Address,
    pub task_id: u64,
}

fn save(env: &Env, key: &DataKey, task: &Task) {
    const DAY: u32 = 17_280;
    let storage = env.storage().persistent();
    storage.set(key, task);
    storage.extend_ttl(key, 59 * DAY, 60 * DAY);
    env.storage().instance().extend_ttl(29 * DAY, 30 * DAY);
}

fn load(env: &Env, key: &DataKey) -> Result<Task, Error> {
    env.storage().persistent().get(key).ok_or(Error::TaskNotFound)
}

fn load_open(env: &Env, key: &DataKey) -> Result<Task, Error> {
    let task = load(env, key)?;
    match task.status {
        TaskStatus::Open => Ok(task),
        TaskStatus::Settled => Err(Error::TaskAlreadySettled),
        TaskStatus::Cancelled => Err(Error::TaskCancelled),
    }
}

#[contract]
pub struct Coordinator;

#[contractimpl]
impl Coordinator {
    pub fn create_task(
        env: Env,
        owner: Address,
        task_id: u64,
        vault: Address,
        token: Address,
        workers: Vec<Address>,
        vendors: Vec<Address>,
        max_amount: i128,
        deadline: u64,
    ) -> Result<(), Error> {
        owner.require_auth();
        let key = DataKey::Task(owner.clone(), task_id);
        if env.storage().persistent().has(&key) {
            return Err(Error::TaskAlreadyExists);
        }
        let now = env.ledger().timestamp();
        if max_amount <= 0
            || deadline <= now
            || deadline - now > MAX_TASK_SECS
            || workers.is_empty()
            || vendors.is_empty()
            || workers.len() > MAX_WORKERS
            || vendors.len() > MAX_VENDORS
            || has_duplicates(&workers)
            || has_duplicates(&vendors)
            // A vendor equal to the vault nets to a zero balance delta, and
            // a vendor equal to this coordinator would trap the payment
            // (the coordinator has no withdraw path).
            || vendors.contains(&vault)
            || vendors.contains(&env.current_contract_address())
        {
            return Err(Error::InvalidTask);
        }
        save(&env, &key, &Task {
            owner: owner.clone(),
            vault,
            token,
            workers,
            vendors,
            max_amount,
            deadline,
            status: TaskStatus::Open,
            winner: None,
            recipient: None,
            amount: 0,
        });
        TaskCreated { owner, task_id }.publish(&env);
        Ok(())
    }

    pub fn settle_task(
        env: Env,
        worker: Address,
        owner: Address,
        task_id: u64,
        recipient: Address,
        amount: i128,
        memo: String,
    ) -> Result<(), Error> {
        worker.require_auth();
        let key = DataKey::Task(owner.clone(), task_id);
        let mut task = load_open(&env, &key)?;
        if env.ledger().timestamp() >= task.deadline {
            return Err(Error::TaskExpired);
        }
        if !task.workers.contains(&worker) {
            return Err(Error::WorkerNotAuthorized);
        }
        if !task.vendors.contains(&recipient) {
            return Err(Error::RecipientNotAllowed);
        }
        if amount <= 0 {
            return Err(Error::InvalidAmount);
        }
        if amount > task.max_amount {
            return Err(Error::ExceedsTaskMax);
        }
        if memo.len() > 64 {
            return Err(Error::MemoTooLong);
        }

        let agent = env.current_contract_address();
        let vault = VaultClient::new(&env, &task.vault);
        let policy = match vault.try_get_policy(&owner, &agent) {
            Ok(Ok(policy)) => policy,
            Err(Ok(vault_error)) => return Err(map_vault_error(vault_error)),
            _ => return Err(Error::VaultRejected),
        };
        if policy.token != task.token {
            return Err(Error::TokenMismatch);
        }

        // A Settled record must attest a payment that actually happened,
        // even if task.vault is a fake that returns Ok without transferring.
        // Verify the recipient's balance in task.token rises by exactly
        // `amount` across pay(). This also means fee-on-transfer tokens are
        // unsupported, and the token contract itself remains owner-trusted.
        let token = TokenClient::new(&env, &task.token);
        let Ok(Ok(balance_before)) = token.try_balance(&recipient) else {
            return Err(Error::PaymentNotVerified);
        };

        // Returning an error after this write rolls back the entire settlement.
        task.status = TaskStatus::Settled;
        task.winner = Some(worker.clone());
        task.recipient = Some(recipient.clone());
        task.amount = amount;
        save(&env, &key, &task);
        match vault.try_pay(&agent, &owner, &recipient, &amount, &memo) {
            Ok(Ok(())) => {}
            Err(Ok(vault_error)) => return Err(map_vault_error(vault_error)),
            _ => return Err(Error::VaultRejected),
        }
        let Ok(Ok(balance_after)) = token.try_balance(&recipient) else {
            return Err(Error::PaymentNotVerified);
        };
        if balance_after.checked_sub(balance_before) != Some(amount) {
            return Err(Error::PaymentNotVerified);
        }
        TaskSettled {
            owner,
            task_id,
            winner: worker,
            recipient,
            amount,
        }
        .publish(&env);
        Ok(())
    }

    pub fn cancel_task(env: Env, owner: Address, task_id: u64) -> Result<(), Error> {
        owner.require_auth();
        let key = DataKey::Task(owner.clone(), task_id);
        let mut task = load_open(&env, &key)?;
        task.status = TaskStatus::Cancelled;
        save(&env, &key, &task);
        TaskCancelled { owner, task_id }.publish(&env);
        Ok(())
    }

    pub fn get_task(env: Env, owner: Address, task_id: u64) -> Result<Task, Error> {
        load(&env, &DataKey::Task(owner, task_id))
    }
}

#[cfg(test)]
mod test;
