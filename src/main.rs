mod app;
mod remote_ui;
use cosmic_ext_nebula_applet::{config::local_ip, remote, wol::{self, Mac}};

fn main() -> cosmic::iced::Result {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.is_empty() {
        cosmic_ext_nebula_applet::calls::start();
        return cosmic::applet::run::<app::App>(());
    }
    if args.as_slice() == ["--help"] {
        println!("cosmic-ext-nebula-applet\n  (no arguments)    COSMIC applet\n  --wake MAC [BROADCAST]    send standard UDP magic packet\n  --wake-saved    send magic packet directly using saved settings\n  --probe-ble    connect to saved paired Bluetooth device and inspect GATT (no writes)\n  --wake-bluetooth    experimental Bluetooth connection wake with explicit network wake if available\n  --find-wake    reuse saved pairing; automatically verify power or report a network-online candidate\n  --test-ble-power MODE --confirmed-standby    one manual POWER press/release experiment (toggle)\n  --probe IP    test Remote v2 TCP reachability\n  --pause-mute    pause and mute the saved paired projector (if awake)\n  --version");
        return Ok(());
    }
    if args.as_slice() == ["--version"] {
        println!("{}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(e) => { eprintln!("Cannot start runtime: {e}"); std::process::exit(1); }
    };
    let result: Result<String, String> = runtime.block_on(async {
        match args.as_slice() {
            [flag, mac] if flag == "--wake" => {
                wol::wake(Mac::wifi(mac)?, std::net::Ipv4Addr::BROADCAST).await?;
                Ok("Magic packet sent; wake not confirmed.".into())
            }
            [flag, mac, destination] if flag == "--wake" => {
                wol::wake(Mac::wifi(mac)?, wol::parse_destination(destination)?).await?;
                Ok("Magic packet sent; wake not confirmed.".into())
            }
            [flag] if flag == "--wake-saved" => {
                let config = cosmic_ext_nebula_applet::config::Config::load()?;
                let ip = if config.ip.is_empty() { None } else { Some(local_ip(&config.ip)?) };
                let mac = if config.wifi_mac.is_empty() { None } else { Some(Mac::wifi(&config.wifi_mac)?) };
                remote::magic_packet(ip, mac, wol::parse_destination(&config.broadcast)?).await
            }
            [flag] if flag == "--wake-bluetooth" => {
                let config = cosmic_ext_nebula_applet::config::Config::load()?;
                let ip = if config.ip.is_empty() { None } else { Some(local_ip(&config.ip)?) };
                remote::wake_bluetooth(ip, Mac::parse(&config.bluetooth_mac)?).await
            }
            [flag] if flag == "--find-wake" => {
                let config = cosmic_ext_nebula_applet::config::Config::load_existing()?;
                println!("Applet configuration: {}", cosmic_ext_nebula_applet::config::Config::path()?.display());
                cosmic_ext_nebula_applet::wake_test::find(&config).await
            }
            [flag, mode, confirm] if flag == "--test-ble-power" && confirm == "--confirmed-standby" => {
                let config = cosmic_ext_nebula_applet::config::Config::load_existing()?;
                println!("Applet configuration: {}", cosmic_ext_nebula_applet::config::Config::path()?.display());
                cosmic_ext_nebula_applet::wake_test::manual_power(&config, cosmic_ext_nebula_applet::nebula_ble::TestMode::parse(mode)?).await
            }
            [flag] if flag == "--probe-ble" => {
                let config = cosmic_ext_nebula_applet::config::Config::load()?;
                cosmic_ext_nebula_applet::bluetooth::probe(Mac::parse(&config.bluetooth_mac)?).await
            }
            [flag] if flag == "--pause-mute" => {
                let config = cosmic_ext_nebula_applet::config::Config::load()?;
                remote::interrupt(local_ip(&config.ip)?, true, true).await
            }
            [flag, ip] if flag == "--probe" => {
                if remote::reachable(local_ip(ip)?).await {
                    Ok("TCP 6466 reachable; power state unknown.".into())
                } else {
                    Err("TCP 6466 unreachable; power state unknown.".into())
                }
            }
            _ => Err("Invalid arguments. See --help.".into()),
        }
    });
    match result {
        Ok(message) => println!("{message}"),
        Err(message) => { eprintln!("{message}"); std::process::exit(1); }
    }
    Ok(())
}
