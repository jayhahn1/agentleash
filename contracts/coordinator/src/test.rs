use super::*;
use soroban_sdk::{
    testutils::{Address as _, EnvTestConfig, Ledger, MockAuth, MockAuthInvoke},
    token, vec, IntoVal, Val,
};

mod vault {
    soroban_sdk::contractimport!(file = "../../target/wasm32v1-none/release/agentleash.wasm");
}

const ID: u64 = 1;
const DEADLINE: u64 = 600;
const DEPOSIT: i128 = 1000;

struct Fixture {
    env: Env,
    coordinator: CoordinatorClient<'static>,
    vault: vault::Client<'static>,
    token: token::Client<'static>,
    owner: Address,
    a: Address,
    b: Address,
    alpha: Address,
    beta: Address,
}

impl Fixture {
    fn new(per_tx: i128) -> Self {
        let env = Env::new_with_config(EnvTestConfig {
            capture_snapshot_at_drop: false,
            ..Default::default()
        });
        env.mock_all_auths();
        let owner = Address::generate(&env);
        let asset = env.register_stellar_asset_contract_v2(owner.clone()).address();
        token::StellarAssetClient::new(&env, &asset).mint(&owner, &DEPOSIT);
        let vault = vault::Client::new(&env, &env.register(vault::WASM, ()));
        vault.init(&owner);
        vault.deposit(&owner, &asset, &DEPOSIT);
        let f = Self {
            coordinator: CoordinatorClient::new(&env, &env.register(Coordinator, ())),
            vault,
            token: token::Client::new(&env, &asset),
            owner,
            a: Address::generate(&env),
            b: Address::generate(&env),
            alpha: Address::generate(&env),
            beta: Address::generate(&env),
            env,
        };
        f.set_policy(per_tx);
        f.create(ID, &asset);
        f
    }

    fn set_policy(&self, per_tx: i128) {
        self.vault.set_policy(&self.owner, &self.coordinator.address, &vault::Policy {
            token: self.token.address.clone(),
            per_tx_limit: per_tx, period_limit: 500, period_secs: 3600,
            expires_at: 7200, allowlist_enabled: false, active: true,
        });
    }

    fn workers(&self) -> Vec<Address> {
        vec![&self.env, self.a.clone(), self.b.clone()]
    }

    fn vendors(&self) -> Vec<Address> {
        vec![&self.env, self.alpha.clone(), self.beta.clone()]
    }

    fn create(&self, id: u64, token: &Address) {
        self.coordinator.create_task(&self.owner, &id, &self.vault.address, token,
            &self.workers(), &self.vendors(), &100, &DEADLINE);
    }

    fn assert_duplicate(&self, id: u64) {
        assert_eq!(self.coordinator.try_create_task(&self.owner, &id, &self.vault.address,
            &self.token.address, &self.workers(), &self.vendors(), &100, &DEADLINE),
            Err(Ok(Error::TaskAlreadyExists)));
    }

    fn memo(&self) -> String {
        String::from_str(&self.env, "delivery")
    }

    fn settle(&self, worker: &Address, vendor: &Address, amount: i128) -> Result<(), Error> {
        match self.coordinator.try_settle_task(worker, &self.owner, &ID, vendor, &amount, &self.memo()) {
            Ok(Ok(())) => Ok(()),
            Err(Ok(error)) => Err(error),
            other => panic!("unexpected invocation result: {:?}", other),
        }
    }

    fn task(&self) -> Task {
        self.coordinator.get_task(&self.owner, &ID)
    }

    fn assert_paid(&self, alpha: i128, beta: i128) {
        assert_eq!(self.token.balance(&self.alpha), alpha);
        assert_eq!(self.token.balance(&self.beta), beta);
        let remaining = DEPOSIT - alpha - beta;
        assert_eq!(self.token.balance(&self.vault.address), remaining);
        assert_eq!(self.vault.get_balance(&self.owner, &self.token.address), remaining);
        assert_eq!(self.vault.get_spent(&self.owner, &self.coordinator.address).spent, alpha + beta);
    }

    fn assert_unpaid(&self) {
        let task = self.task();
        assert_eq!(task.status, TaskStatus::Open);
        assert_eq!((task.winner, task.recipient, task.amount), (None, None, 0));
        self.assert_paid(0, 0);
    }

    fn authorize(&self, signer: &Address, fn_name: &str, args: Vec<Val>) {
        self.env.mock_auths(&[MockAuth {
            address: signer,
            invoke: &MockAuthInvoke {
                contract: &self.coordinator.address, fn_name, args, sub_invokes: &[],
            },
        }]);
    }

    fn authorize_a_settlement(&self, signer: &Address) {
        self.authorize(signer, "settle_task",
            (&self.a, &self.owner, ID, &self.alpha, 80_i128, self.memo()).into_val(&self.env));
    }
}

#[test]
fn race_and_fresh_retry() {
    let f = Fixture::new(100);
    f.settle(&f.a, &f.alpha, 80).unwrap();
    for _ in 0..2 {
        assert!(f.vault.remaining(&f.owner, &f.coordinator.address) >= 70);
        assert_eq!(f.settle(&f.b, &f.beta, 70), Err(Error::TaskAlreadySettled));
    }
    f.assert_paid(80, 0);
    let task = f.task();
    assert_eq!(task.status, TaskStatus::Settled);
    assert_eq!(task.winner, Some(f.a));
    assert_eq!(task.recipient, Some(f.alpha));
    assert_eq!(task.amount, 80);
}

#[test]
fn reverse_race() {
    let f = Fixture::new(100);
    f.settle(&f.b, &f.beta, 70).unwrap();
    assert_eq!(f.settle(&f.a, &f.alpha, 80), Err(Error::TaskAlreadySettled));
    f.assert_paid(0, 70);
    assert_eq!(f.task().winner, Some(f.b));
}

#[test]
fn outsider_cannot_claim_task() {
    let f = Fixture::new(100);
    assert_eq!(f.settle(&Address::generate(&f.env), &f.alpha, 80), Err(Error::WorkerNotAuthorized));
    f.assert_unpaid();
    f.settle(&f.a, &f.alpha, 80).unwrap();
    f.assert_paid(80, 0);
}

#[test]
fn vendor_and_amount_checks() {
    let f = Fixture::new(100);
    assert_eq!(f.settle(&f.a, &f.b, 80), Err(Error::RecipientNotAllowed));
    f.assert_unpaid();
    assert_eq!(f.settle(&f.a, &f.alpha, 101), Err(Error::ExceedsTaskMax));
    f.assert_unpaid();
    assert_eq!(f.settle(&f.a, &f.alpha, 0), Err(Error::InvalidAmount));
    f.assert_unpaid();
}

#[test]
fn revocation_rolls_back_settlement() {
    let f = Fixture::new(100);
    f.vault.revoke(&f.owner, &f.coordinator.address);
    assert_eq!(f.settle(&f.a, &f.alpha, 80), Err(Error::VaultPolicyRevoked));
    f.assert_unpaid();
    f.set_policy(100);
    f.settle(&f.b, &f.beta, 70).unwrap();
    f.assert_paid(0, 70);
}

#[test]
fn vault_limit_rolls_back_settlement() {
    let f = Fixture::new(50);
    assert_eq!(f.settle(&f.a, &f.alpha, 80), Err(Error::VaultLimitExceeded));
    f.assert_unpaid();
    f.settle(&f.a, &f.alpha, 50).unwrap();
    f.assert_paid(50, 0);
}

#[test]
fn id_never_reusable() {
    let f = Fixture::new(100);
    f.assert_duplicate(ID);
    f.settle(&f.a, &f.alpha, 80).unwrap();
    f.assert_duplicate(ID);
    f.create(2, &f.token.address);
    f.coordinator.cancel_task(&f.owner, &2);
    f.assert_duplicate(2);
}

#[test]
fn cancellation_is_terminal() {
    let f = Fixture::new(100);
    f.coordinator.cancel_task(&f.owner, &ID);
    assert_eq!(f.task().status, TaskStatus::Cancelled);
    assert_eq!(f.settle(&f.a, &f.alpha, 80), Err(Error::TaskCancelled));
    f.assert_paid(0, 0);
    f.create(2, &f.token.address);
    f.coordinator.settle_task(&f.a, &f.owner, &2, &f.alpha, &80, &f.memo());
    assert_eq!(f.coordinator.try_cancel_task(&f.owner, &2), Err(Ok(Error::TaskAlreadySettled)));
}

#[test]
fn expired_task() {
    let f = Fixture::new(100);
    for now in [DEADLINE, DEADLINE + 1] {
        f.env.ledger().set_timestamp(now);
        assert_eq!(f.settle(&f.a, &f.alpha, 80), Err(Error::TaskExpired));
        f.assert_unpaid();
    }
}

#[test]
fn worker_only_auth_reaches_real_token_transfer() {
    // Worker A alone authorizes; no blanket mock, no sub-invokes for the
    // coordinator -> vault -> token nested calls.
    let f = Fixture::new(100);
    f.authorize_a_settlement(&f.a);
    f.settle(&f.a, &f.alpha, 80).unwrap();
    f.assert_paid(80, 0);

    // Same for worker B on a fresh fixture: each worker authenticates
    // independently through the coordinator.
    let g = Fixture::new(100);
    g.authorize(&g.b, "settle_task",
        (&g.b, &g.owner, ID, &g.beta, 70_i128, g.memo()).into_val(&g.env));
    g.settle(&g.b, &g.beta, 70).unwrap();
    g.assert_paid(0, 70);
}

#[test]
fn auth_boundaries() {
    let f = Fixture::new(100);
    f.authorize_a_settlement(&f.b);
    assert!(matches!(f.coordinator.try_settle_task(&f.a, &f.owner, &ID, &f.alpha, &80, &f.memo()), Err(Err(_))));
    f.assert_unpaid();
    f.env.mock_auths(&[]);
    assert!(matches!(f.coordinator.try_create_task(&f.owner, &2, &f.vault.address, &f.token.address,
        &f.workers(), &f.vendors(), &100, &DEADLINE), Err(Err(_))));
    assert_eq!(f.coordinator.try_get_task(&f.owner, &2), Err(Ok(Error::TaskNotFound)));
    f.authorize(&f.b, "cancel_task", (&f.owner, ID).into_val(&f.env));
    assert!(matches!(f.coordinator.try_cancel_task(&f.owner, &ID), Err(Err(_))));
    f.assert_unpaid();
}

#[test]
fn mismatched_token() {
    let f = Fixture::new(100);
    let other = f.env.register_stellar_asset_contract_v2(f.owner.clone()).address();
    f.create(2, &other);
    let before = f.coordinator.get_task(&f.owner, &2);
    assert_eq!(before.status, TaskStatus::Open);
    assert_eq!(f.coordinator.try_settle_task(&f.a, &f.owner, &2, &f.alpha, &80, &f.memo()),
        Err(Ok(Error::TokenMismatch)));
    assert_eq!(f.coordinator.get_task(&f.owner, &2), before);
    f.assert_paid(0, 0);
}

#[test]
fn invalid_task_parameters() {
    let f = Fixture::new(100);
    let now = f.env.ledger().timestamp();
    for (workers, vendors, max, deadline) in [
        (vec![&f.env], f.vendors(), 100, DEADLINE),
        (f.workers(), vec![&f.env], 100, DEADLINE),
        (f.workers(), f.vendors(), 0, DEADLINE),
        (f.workers(), f.vendors(), 100, now),
    ] {
        assert_eq!(
            f.coordinator.try_create_task(
                &f.owner, &2, &f.vault.address, &f.token.address,
                &workers, &vendors, &max, &deadline,
            ),
            Err(Ok(Error::InvalidTask))
        );
    }
}

#[test]
fn same_id_for_another_owner_requires_their_own_policy() {
    let f = Fixture::new(100);
    let other = Address::generate(&f.env);
    f.coordinator.create_task(
        &other, &ID, &f.vault.address, &f.token.address,
        &f.workers(), &f.vendors(), &100, &DEADLINE,
    );
    assert_eq!(
        f.coordinator.try_settle_task(&f.a, &other, &ID, &f.alpha, &80, &f.memo()),
        Err(Ok(Error::VaultPolicyNotFound))
    );
    assert_eq!(f.coordinator.get_task(&other, &ID).status, TaskStatus::Open);
    f.assert_unpaid();
}

// A vault that lies: get_policy names the real token, pay returns Ok
// without transferring anything. Settlement must not be recorded.
#[contract]
pub struct FakeVault;

#[contractimpl]
impl FakeVault {
    pub fn init(env: Env, token: Address) {
        env.storage().instance().set(&0u32, &token);
    }

    pub fn get_policy(env: Env, _owner: Address, _agent: Address) -> Result<Policy, VaultError> {
        Ok(Policy {
            token: env.storage().instance().get(&0u32).unwrap(),
            per_tx_limit: i128::MAX,
            period_limit: i128::MAX,
            period_secs: 3600,
            expires_at: u64::MAX,
            allowlist_enabled: false,
            active: true,
        })
    }

    pub fn pay(
        _env: Env,
        _agent: Address,
        _owner: Address,
        _recipient: Address,
        _amount: i128,
        _memo: String,
    ) -> Result<(), VaultError> {
        Ok(())
    }
}

#[test]
fn fake_vault_payment_is_not_attested() {
    let f = Fixture::new(100);
    let fake = f.env.register(FakeVault, ());
    FakeVaultClient::new(&f.env, &fake).init(&f.token.address);
    f.coordinator.create_task(&f.owner, &2, &fake, &f.token.address,
        &f.workers(), &f.vendors(), &100, &DEADLINE);
    assert_eq!(
        f.coordinator.try_settle_task(&f.a, &f.owner, &2, &f.alpha, &80, &f.memo()),
        Err(Ok(Error::PaymentNotVerified))
    );
    let task = f.coordinator.get_task(&f.owner, &2);
    assert_eq!(task.status, TaskStatus::Open);
    assert_eq!((task.winner, task.recipient, task.amount), (None, None, 0));
    f.assert_paid(0, 0);
    // The real task is unaffected and still settles.
    f.settle(&f.a, &f.alpha, 80).unwrap();
    f.assert_paid(80, 0);
}

#[test]
fn create_task_bounds() {
    let f = Fixture::new(100);
    let now = f.env.ledger().timestamp();
    let mut many_workers = f.workers();
    for _ in 0..31 {
        many_workers.push_back(Address::generate(&f.env));
    }
    assert_eq!(many_workers.len(), 33);
    let dup_workers = vec![&f.env, f.a.clone(), f.a.clone()];
    let dup_vendors = vec![&f.env, f.alpha.clone(), f.alpha.clone()];
    let vault_vendor = vec![&f.env, f.vault.address.clone()];
    let coordinator_vendor = vec![&f.env, f.coordinator.address.clone()];
    for (workers, vendors, deadline) in [
        (many_workers, f.vendors(), DEADLINE),
        (dup_workers, f.vendors(), DEADLINE),
        (f.workers(), dup_vendors, DEADLINE),
        (f.workers(), vault_vendor, DEADLINE),
        (f.workers(), coordinator_vendor, DEADLINE),
        (f.workers(), f.vendors(), now + 60 * 86_400),
    ] {
        assert_eq!(
            f.coordinator.try_create_task(
                &f.owner, &2, &f.vault.address, &f.token.address,
                &workers, &vendors, &100, &deadline,
            ),
            Err(Ok(Error::InvalidTask))
        );
    }
    assert_eq!(f.coordinator.try_get_task(&f.owner, &2), Err(Ok(Error::TaskNotFound)));
}

#[test]
fn memo_is_capped() {
    let f = Fixture::new(100);
    let long = String::from_str(&f.env, &"x".repeat(65));
    assert_eq!(
        f.coordinator.try_settle_task(&f.a, &f.owner, &ID, &f.alpha, &80, &long),
        Err(Ok(Error::MemoTooLong))
    );
    f.assert_unpaid();
}
