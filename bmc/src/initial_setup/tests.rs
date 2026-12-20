// Copyright (C) 2026  Braiins Forge s.r.o.
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.
//
// Braiins Systems s.r.o. and Braiins Forge s.r.o. each reserve the right
// to grant any party a license to this program, or any part thereof,
// under any terms, and such a grant shall be considered distinct from
// the grant above.

use std::path::{Path, PathBuf};

use bmc_net::mock::MockNetworkManager;
use bmc_platform::{BosPlatform, HardwareProfile};
use bmc_scheduler::JobScheduler;

use super::*;
use crate::compositor::testing::RecordingCompositor;
use crate::system_upgrade;
use crate::test_support::{
    BosminerConfig, Loopback, ServiceCall, ServiceRecorder, StubFirmwareIndex, StubManager,
    StubPackageBackend, StubWidgetLifecycle,
};

/// A device at `state`'s step whose config holds settings no default would give.
struct Device {
    setup: InitialSetup<StubManager, StubFirmwareIndex>,
    config_path: PathBuf,
    _dir: tempfile::TempDir,
    _timezone: watch::Sender<Timezone>,
}

impl Device {
    async fn deck_at(state: BmcState) -> Self {
        Self::at(BosPlatform::Bmc1, state).await
    }

    async fn at(platform: BosPlatform, state: BmcState) -> Self {
        let (factory_default, setup_pending) = match state {
            BmcState::FactoryDefault => (true, true),
            BmcState::SetupPending => (false, true),
            BmcState::Operational => (false, false),
            BmcState::WifiReconfiguration | BmcState::Unsupported => {
                panic!("BUG: the mock provisioning starts at no {state} step")
            }
        };
        let manager = StubManager::with_network(MockNetworkManager::with_provisioning(
            factory_default,
            setup_pending,
        ));
        Self::with(manager, platform).await
    }

    /// A BMM101 at the settings step whose services `services` records.
    async fn miner(services: &ServiceRecorder) -> Self {
        let manager = StubManager::with_services(
            MockNetworkManager::with_provisioning(false, true),
            services.clone(),
            Loopback::Up,
        );
        Self::with(manager, BosPlatform::Bmm1).await
    }

    async fn with(manager: StubManager, platform: BosPlatform) -> Self {
        let dir = tempfile::tempdir().expect("BUG: test tempdir creation must succeed");
        let config_path = dir.path().join("config.json");
        let (mut config, _accounts) = ConfigHandle::init(
            config_path.clone(),
            crate::config::ConfigDefaults::for_tests(platform.product()),
        )
        .await;
        config.set_time_system(TimeSystem::Hour12);
        config.set_temperature_unit(TemperatureUnit::Fahrenheit);
        config.set_unit_system(UnitSystem::Imperial);
        config.set_data_collection(false);
        config
            .save()
            .await
            .expect("BUG: a config in a fresh tempdir saves");

        let manager = Arc::new(manager.on(platform));
        let (timezone, timezone_receiver) = watch::channel(Timezone::default());
        let capabilities = HardwareProfile::for_product(platform.product()).capabilities();
        let upgrades = SystemUpgradeService::new(
            StubFirmwareIndex,
            &dir.path().join("upgrade.img"),
            Arc::clone(&manager),
            system_upgrade::StateService::new(),
            JobScheduler::init(timezone_receiver, None).await,
            tokio::time::Instant::now(),
            capabilities,
            Arc::new(StubPackageBackend),
            Arc::new(StubWidgetLifecycle),
            dir.path().join("pending-install.json"),
        );
        let setup = InitialSetup::new(
            manager,
            Arc::new(AtomicBool::new(false)),
            Arc::new(RwLock::new(config)),
            upgrades,
        );
        Self {
            setup,
            config_path,
            _dir: dir,
            _timezone: timezone,
        }
    }

    async fn state(&self) -> BmcState {
        self.setup
            .manager
            .network_manager()
            .provisioning()
            .device_state()
            .await
    }

    async fn autoupgrade_enabled(&self) -> bool {
        self.setup.config_handle.read().await.autoupgrade().enabled
    }
}

/// The saved config apart from the automatic upgrades, the one setting finishing turns on.
fn saved_settings(path: &Path) -> serde_json::Value {
    let saved = std::fs::read(path).expect("BUG: the test saved the config first");
    let mut settings: serde_json::Value =
        serde_json::from_slice(&saved).expect("BUG: a saved config is JSON");
    settings
        .as_object_mut()
        .expect("BUG: a saved config is a JSON object")
        .remove("autoupgrade");
    settings
}

#[tokio::test]
async fn finishing_on_the_device_keeps_every_saved_setting() {
    let deck = Device::deck_at(BmcState::SetupPending).await;
    let before = saved_settings(&deck.config_path);

    deck.setup
        .finish_on_device()
        .await
        .expect("BUG: a Deck at the settings step finishes");

    assert_eq!(
        saved_settings(&deck.config_path),
        before,
        "the settings of the white-label build are the customer's defaults"
    );
}

#[tokio::test]
async fn finishing_on_the_device_turns_automatic_upgrades_on() {
    let deck = Device::deck_at(BmcState::SetupPending).await;

    deck.setup
        .finish_on_device()
        .await
        .expect("BUG: a Deck at the settings step finishes");

    assert!(
        deck.autoupgrade_enabled().await,
        "a Deck finished on itself is kept up to date as one finished in a browser"
    );
}

#[tokio::test]
async fn finishing_on_the_device_leaves_the_setup() {
    let deck = Device::deck_at(BmcState::SetupPending).await;
    let mut events = deck.setup.subscribe();

    deck.setup
        .finish_on_device()
        .await
        .expect("BUG: a Deck at the settings step finishes");

    assert_eq!(deck.state().await, BmcState::Operational);
    assert_eq!(
        *events.borrow_and_update(),
        Some(InitSetupState::DeviceSetupSuccess),
        "the setup screen shows the ready screen on this event"
    );
}

#[tokio::test]
async fn finishing_is_refused_once_the_setup_is_done() {
    let deck = Device::deck_at(BmcState::Operational).await;

    let refused = deck.setup.finish_on_device().await;

    assert!(
        matches!(
            refused,
            Err(FinishOnDeviceError::NotAtSettingsStep(
                BmcState::Operational
            ))
        ),
        "{refused:?}"
    );
    assert!(!deck.autoupgrade_enabled().await);
}

#[tokio::test]
async fn finishing_is_refused_before_the_wifi_is_joined() {
    let deck = Device::deck_at(BmcState::FactoryDefault).await;

    let refused = deck.setup.finish_on_device().await;

    assert!(
        matches!(
            refused,
            Err(FinishOnDeviceError::NotAtSettingsStep(
                BmcState::FactoryDefault
            ))
        ),
        "{refused:?}"
    );
    assert_eq!(deck.state().await, BmcState::FactoryDefault);
}

#[tokio::test]
async fn a_miner_is_refused_for_it_takes_its_pool_on_the_settings_page() {
    let miner = Device::at(BosPlatform::Bmm1, BmcState::SetupPending).await;

    let refused = miner.setup.finish_on_device().await;

    assert!(
        matches!(refused, Err(FinishOnDeviceError::MinerNeedsPool)),
        "{refused:?}"
    );
    assert_eq!(
        miner.state().await,
        BmcState::SetupPending,
        "finishing without a pool would leave it mining nothing"
    );
}

#[tokio::test]
async fn a_failed_save_leaves_the_deck_at_the_settings_step_to_try_again() {
    let deck = Device::deck_at(BmcState::SetupPending).await;
    // A full directory in the config's place refuses the file that would replace it.
    std::fs::remove_file(&deck.config_path).expect("BUG: the test saved the config first");
    std::fs::create_dir(&deck.config_path).expect("BUG: the test owns its tempdir");
    std::fs::write(deck.config_path.join("occupied"), "").expect("BUG: the test owns its tempdir");

    let failed = deck.setup.finish_on_device().await;

    assert!(
        matches!(
            failed,
            Err(FinishOnDeviceError::Setup(
                DeviceSetupError::SyncConfigData(_)
            ))
        ),
        "{failed:?}"
    );
    assert_eq!(deck.state().await, BmcState::SetupPending);
}

/// Serve one `finish_setup` from the overlay on `deck`.
async fn overlay_finishes(deck: &Device, compositor: &RecordingCompositor) {
    let (commands, received) = tokio::sync::mpsc::unbounded_channel();
    commands
        .send(DeviceInfoCommand::FinishSetup)
        .expect("BUG: the receiver is held below");
    drop(commands);
    serve_device_info(received, &deck.setup, compositor).await;
}

#[tokio::test]
async fn the_overlay_finishes_the_setup_and_hears_no_failure() {
    let deck = Device::deck_at(BmcState::SetupPending).await;
    let compositor = RecordingCompositor::default();

    overlay_finishes(&deck, &compositor).await;

    assert_eq!(deck.state().await, BmcState::Operational);
    assert_eq!(compositor.finish_setup_failed_broadcast_count(), 0);
}

#[tokio::test]
async fn a_refused_finish_is_answered_so_the_dialog_does_not_wait_forever() {
    let deck = Device::deck_at(BmcState::Operational).await;
    let compositor = RecordingCompositor::default();

    overlay_finishes(&deck, &compositor).await;

    assert_eq!(compositor.finish_setup_failed_broadcast_count(), 1);
}

type Setup = InitialSetup<StubManager, StubFirmwareIndex>;

/// procd's respawn delay for boser: how long a crashed boser takes to write the config.
const BOSER_RESPAWN: Duration = Duration::from_secs(5);

/// A loopback outage after `network restart` returns, at least as long as a BMM101's.
const LOOPBACK_DOWN: Duration = Duration::from_secs(5);

struct Run {
    manager: Arc<StubManager>,
    state: StateService,
    task: JoinHandle<()>,
    outcome: oneshot::Receiver<Result<(), DeviceSetupError>>,
}

fn start(services: &ServiceRecorder, loopback: Loopback) -> Run {
    let manager = Arc::new(StubManager::with_services(
        MockNetworkManager::with_provisioning(false, true),
        services.clone(),
        loopback,
    ));
    let in_progress = Arc::new(AtomicBool::new(false));
    let held = SetupInProgress::new(&in_progress).expect("BUG: nothing else holds a fresh flag");
    let state = StateService::new();
    let (done, outcome) = oneshot::channel();
    let task = tokio::spawn(Setup::finish_miner_setup(
        held,
        manager.clone(),
        state.clone(),
        None,
        None,
        done,
    ));
    Run {
        manager,
        state,
        task,
        outcome,
    }
}

fn started(service: &str, bosminer_config: BosminerConfig) -> ServiceCall {
    ServiceCall::Control {
        service: service.to_owned(),
        bosminer_config,
    }
}

#[tokio::test(start_paused = true)]
async fn setup_stays_pending_while_loopback_is_down() {
    let dir = tempfile::tempdir().expect("BUG: create a temp dir");
    let config = dir.path().join("bosminer.toml");
    let services = ServiceRecorder::new(config.clone());
    let run = start(&services, Loopback::Down);

    let outcome = run
        .outcome
        .await
        .expect("BUG: the setup reports its outcome");

    assert!(
        matches!(outcome, Err(DeviceSetupError::NetworkNotReady)),
        "{outcome:?}"
    );
    assert!(
        run.manager
            .network_manager()
            .provisioning()
            .is_setup_pending()
            .await,
        "a device left in setup can take the setup again"
    );
    assert_eq!(services.calls(), []);
}

#[tokio::test(start_paused = true)]
async fn setup_goes_on_once_loopback_comes_back() {
    let dir = tempfile::tempdir().expect("BUG: create a temp dir");
    let config = dir.path().join("bosminer.toml");
    std::fs::write(&config, "").expect("BUG: write the config as boser would");
    let services = ServiceRecorder::new(config.clone());
    let loopback = Loopback::BackAt(tokio::time::Instant::now() + LOOPBACK_DOWN);
    let run = start(&services, loopback);

    let outcome = run
        .outcome
        .await
        .expect("BUG: the setup reports its outcome");

    assert!(outcome.is_ok(), "{outcome:?}");
}

#[tokio::test(start_paused = true)]
async fn a_second_setup_is_refused_until_the_first_one_ends() {
    let dir = tempfile::tempdir().expect("BUG: create a temp dir");
    let config = dir.path().join("bosminer.toml");
    let services = ServiceRecorder::new(config.clone());
    let miner = Device::miner(&services).await;

    let first = tokio::time::timeout(BOSER_RESPAWN, miner.setup.setup_miner(miner_setup())).await;
    assert!(
        first.is_err(),
        "the first setup still waits for boser: {first:?}"
    );
    let second = miner.setup.setup_miner(miner_setup()).await;
    assert!(
        matches!(second, Err(DeviceSetupError::InProgress)),
        "a setup waiting for boser outlives its request and must still refuse another: {second:?}"
    );
    std::fs::write(&config, "").expect("BUG: write the config as boser would");
    tokio::time::sleep(BOSER_RESPAWN).await;

    assert!(
        !miner.setup.in_progress.load(Ordering::Acquire),
        "a finished setup lets the next one in"
    );
}

#[tokio::test(start_paused = true)]
async fn bosminer_waits_until_boser_writes_its_config() {
    let dir = tempfile::tempdir().expect("BUG: create a temp dir");
    let config = dir.path().join("bosminer.toml");
    let services = ServiceRecorder::new(config.clone());
    let run = start(&services, Loopback::Up);
    tokio::spawn(async move {
        tokio::time::sleep(BOSER_RESPAWN).await;
        std::fs::write(config, "").expect("BUG: write the config as boser would");
    });

    let outcome = run
        .outcome
        .await
        .expect("BUG: the setup reports its outcome");

    // Read at once: an outcome sent before the config appeared leaves bosminer out.
    assert_eq!(
        services.calls(),
        [
            started("boser", BosminerConfig::Missing),
            started("bosminer", BosminerConfig::Written)
        ]
    );
    assert!(outcome.is_ok(), "{outcome:?}");
    assert_eq!(
        *run.state.subscribe().borrow(),
        Some(InitSetupState::DeviceSetupSuccess)
    );
    assert!(
        !run.manager
            .network_manager()
            .provisioning()
            .is_setup_pending()
            .await
    );
}

#[tokio::test(start_paused = true)]
async fn bosminer_never_starts_when_boser_writes_no_config() {
    let dir = tempfile::tempdir().expect("BUG: create a temp dir");
    let config = dir.path().join("bosminer.toml");
    let services = ServiceRecorder::new(config.clone());
    let run = start(&services, Loopback::Up);

    let outcome = run
        .outcome
        .await
        .expect("BUG: the setup reports its outcome");
    run.task.await.expect("BUG: the setup task does not panic");

    assert!(
        matches!(outcome, Err(DeviceSetupError::StartServices(_))),
        "{outcome:?}"
    );
    assert_eq!(
        services.calls(),
        [
            started("boser", BosminerConfig::Missing),
            ServiceCall::Reboot
        ]
    );
    assert_eq!(
        *run.state.subscribe().borrow(),
        Some(InitSetupState::UnexpectedError { restarting: true })
    );
}

#[tokio::test(start_paused = true)]
async fn service_failure_after_advance_is_reported() {
    let dir = tempfile::tempdir().expect("BUG: create a temp dir");
    let config = dir.path().join("bosminer.toml");
    std::fs::write(&config, "").expect("BUG: write the config as boser would");
    let services = ServiceRecorder::new(config.clone()).failing("bosminer");
    let run = start(&services, Loopback::Up);

    let outcome = run
        .outcome
        .await
        .expect("BUG: the setup reports its outcome");
    run.task.await.expect("BUG: the setup task does not panic");

    assert!(
        matches!(outcome, Err(DeviceSetupError::StartServices(_))),
        "{outcome:?}"
    );
    assert_eq!(
        services.calls(),
        [
            started("boser", BosminerConfig::Written),
            started("bosminer", BosminerConfig::Written),
            ServiceCall::Reboot
        ]
    );
    assert_eq!(
        *run.state.subscribe().borrow(),
        Some(InitSetupState::UnexpectedError { restarting: true })
    );
}

#[tokio::test(start_paused = true)]
async fn a_dropped_request_does_not_cancel_the_miner_setup() {
    let dir = tempfile::tempdir().expect("BUG: create a temp dir");
    let config = dir.path().join("bosminer.toml");
    let services = ServiceRecorder::new(config.clone());
    let miner = Device::miner(&services).await;

    let request = tokio::time::timeout(BOSER_RESPAWN, miner.setup.setup_miner(miner_setup())).await;
    assert!(
        request.is_err(),
        "the request ends while boser has written no config: {request:?}"
    );
    std::fs::write(&config, "").expect("BUG: write the config as boser would");
    tokio::time::sleep(BOSER_RESPAWN).await;

    assert_eq!(
        services.calls(),
        [
            started("boser", BosminerConfig::Missing),
            started("bosminer", BosminerConfig::Written)
        ]
    );
}

fn miner_setup() -> MinerSetupParams {
    MinerSetupParams {
        device: DeviceSetupConfig {
            timezone: Timezone::default(),
            system_password: None,
            time_system: TimeSystem::default(),
            date_format: DateLayout::default(),
            number_format: NumberStyle::default(),
            data_collection: false,
            temperature_unit: TemperatureUnit::default(),
            unit_system: UnitSystem::default(),
        },
        network: None,
        hostname: None,
        pool: PoolEntry {
            url: "stratum+tcp://pool.example:3333".to_owned(),
            user: "worker".to_owned(),
            password: None,
        },
    }
}
