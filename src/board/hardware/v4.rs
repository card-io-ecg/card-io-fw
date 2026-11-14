use crate::board::{
    drivers::frontend::{Frontend, PoweredFrontend},
    utils::{BlockingDelay, DummyOutputPin},
};
use embassy_time::Delay;
use embedded_hal_bus::spi::ExclusiveDevice;
use esp_hal::{
    gpio::{Input, Level, Output},
    i2c::master::I2c,
    peripherals::DMA_CH0,
    spi::master::{Spi, SpiDma},
    timer::systimer::SystemTimer,
    Async,
};

pub const TOUCH_PIN: u8 = 1;
pub const VBUS_DETECT_PIN: u8 = 17;

pub type DisplayDmaChannel<'a> = DMA_CH0<'a>;

pub type DisplaySpi<'d> = ExclusiveDevice<SpiDma<'d, Async>, DummyOutputPin, Delay>;

pub type AdcSpi = ExclusiveDevice<Spi<'static, Async>, Output<'static>, BlockingDelay>;

pub type BatteryAdcEnablePin = Output<'static>;
pub type VbusDetectPin = Input<'static>;
pub type ChargerStatusPin = Input<'static>;

pub type EcgFrontend = Frontend<AdcSpi, Input<'static>, Output<'static>>;
pub type PoweredEcgFrontend = PoweredFrontend<AdcSpi, Input<'static>, Output<'static>>;

pub type BatteryFgI2c = I2c<'static, Async>;

impl super::startup::StartupResources {
    pub async fn initialize() -> Self {
        let peripherals = Self::common_init();
        esp_alloc::psram_allocator!(peripherals.PSRAM, esp_hal::psram);

        let systimer = SystemTimer::new(peripherals.SYSTIMER);
        esp_rtos::start_with_idle_hook(systimer.alarm0, super::setup_sleep(peripherals.LPWR));

        let display = Self::create_display_driver(
            Self::create_display_spi(
                peripherals.DMA_CH0,
                peripherals.SPI2,
                peripherals.GPIO11,
                peripherals.GPIO14,
                peripherals.GPIO21,
            ),
            peripherals.GPIO12,
            peripherals.GPIO13,
        );

        let frontend = Self::create_frontend_driver(
            Self::create_frontend_spi(
                peripherals.SPI3,
                peripherals.GPIO6,
                peripherals.GPIO7,
                peripherals.GPIO5,
                peripherals.GPIO18,
            ),
            peripherals.GPIO4,
            peripherals.GPIO2,
            Some(peripherals.GPIO38),
            peripherals.GPIO1,
        );

        let battery_monitor = Self::setup_battery_monitor_fg(
            peripherals.I2C0,
            peripherals.GPIO36,
            peripherals.GPIO35,
            peripherals.GPIO17,
            peripherals.GPIO47,
            Output::new(peripherals.GPIO8, Level::Low, Default::default()),
        )
        .await;

        #[cfg(feature = "wifi")]
        crypto_drivers::start(crypto_drivers::Peripherals {
            aes: peripherals.AES,
            aes_dma: peripherals.DMA_CH2,
            sha: peripherals.SHA,
        });

        Self {
            display,
            frontend,
            battery_monitor,
            #[cfg(feature = "wifi")]
            wifi: peripherals.WIFI,
            software_interrupt2: peripherals.FROM_CPU_INTR2,
            flash: peripherals.FLASH,
            clock: Self::create_clock(peripherals.RTC_TIMER),
        }
    }
}
