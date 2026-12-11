//! Individual Target Wake Time (iTWT) on Wi-Fi 6 access points.
//!
//! While the link idles, the station wakes only at the agreed times. Frames in either direction
//! wait for the next wake, so an `Awake` guard tears the agreement down first.

use embassy_time::{with_timeout, Duration};
use esp_hal::time::Duration as HalDuration;
use esp_radio::wifi::{
    twt::{ITwtConfig, ITwtSetupError, SetupCommand},
    WifiController,
};

/// How often the station wakes while the link idles.
const WAKE_INTERVAL: HalDuration = HalDuration::from_secs(5);
const MIN_WAKE: HalDuration = HalDuration::from_millis(8);
/// The wake intervals the station accepts when the access point proposes its own.
const SHORTEST: HalDuration = HalDuration::from_millis(500);
const LONGEST: HalDuration = HalDuration::from_secs(30);
/// Requests often come back to back, like a ping right after a request. The link idles this
/// long before a setup, so each request does not pay for a setup and a teardown.
pub(super) const IDLE_FIRST: Duration = Duration::from_secs(2);
/// The driver applies no timeout. A setup request gives the access point 5 seconds to answer.
const ANSWER: Duration = Duration::from_secs(6);

#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub(super) enum Twt {
    /// Not requested on this link, torn down for an `Awake` guard, or the last request failed on the way.
    Off,
    Active,
    /// The access point has no iTWT, or refused it. Not requested again on this link.
    Unavailable,
}

enum Failure {
    /// The access point answered with other parameters.
    Answer(ITwtConfig),
    /// The access point refused, or the station cannot use iTWT with it.
    Refused,
    /// The request or its answer got lost. A later request can work.
    Lost,
}

/// Requests an agreement. When the access point answers with its own parameters, requests
/// those once.
pub(super) async fn setup(controller: &WifiController<'_>) -> Twt {
    let request = ITwtConfig::default()
        .with_setup_cmd(SetupCommand::Suggest)
        .with_wake_interval(WAKE_INTERVAL)
        .with_min_wake_duration(MIN_WAKE);
    let answer = match request_once(controller, request).await {
        Ok(()) => return Twt::Active,
        Err(Failure::Answer(answer)) => answer,
        Err(Failure::Refused) => return Twt::Unavailable,
        Err(Failure::Lost) => return Twt::Off,
    };
    let command = match answer.setup_cmd() {
        SetupCommand::Alternate => SetupCommand::Suggest,
        SetupCommand::Dictate => SetupCommand::Demand,
        _ => return Twt::Unavailable,
    };
    if !(SHORTEST..=LONGEST).contains(&answer.wake_interval()) {
        info!("iTWT: the access point's interval is out of range");
        return Twt::Unavailable;
    }
    match request_once(controller, answer.with_setup_cmd(command)).await {
        Ok(()) => Twt::Active,
        Err(Failure::Lost) => Twt::Off,
        Err(_) => Twt::Unavailable,
    }
}

async fn request_once(controller: &WifiController<'_>, request: ITwtConfig) -> Result<(), Failure> {
    match with_timeout(ANSWER, controller.itwt_setup(request)).await {
        Ok(Ok(info)) => {
            info!("iTWT agreed: {:?}", info.config);
            Ok(())
        }
        // A lost request or answer comes back with the station's own command.
        Ok(Err(ITwtSetupError::Rejected(failed)))
            if failed.config.setup_cmd() == request.setup_cmd() =>
        {
            info!("iTWT request lost, status {:?}", failed.status);
            Err(Failure::Lost)
        }
        Ok(Err(ITwtSetupError::Rejected(failed))) => match failed.config.setup_cmd() {
            SetupCommand::Alternate | SetupCommand::Dictate => {
                info!("iTWT counter-proposal: {:?}", failed.config);
                Err(Failure::Answer(failed.config))
            }
            _ => {
                info!("iTWT refused: {:?}", failed.config);
                Err(Failure::Refused)
            }
        },
        Ok(Err(err)) => {
            info!("iTWT unavailable: {:?}", err);
            Err(Failure::Refused)
        }
        // The access point can still accept. `teardown` ends such an agreement.
        Err(_) => {
            warn!("iTWT: no answer within {} s", ANSWER.as_secs());
            Err(Failure::Lost)
        }
    }
}

/// Tears down every active agreement, whatever the state says: one can come from a setup that
/// timed out. One flow at a time, because each call waits for the event of its own flow.
pub(super) async fn teardown(controller: &WifiController<'_>) {
    for flow in controller.itwt_flow_id_status().unwrap_or_default() {
        match with_timeout(ANSWER, controller.itwt_teardown(flow)).await {
            Ok(Ok(())) => debug!("iTWT flow {:?} torn down", flow),
            Ok(Err(err)) => warn!("iTWT teardown failed: {:?}", err),
            Err(_) => warn!("iTWT teardown: no answer within {} s", ANSWER.as_secs()),
        }
    }
}
