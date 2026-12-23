//! The Windows service (clients/desktop section 5): registration with the Service
//! Control Manager and the service entry point.

use crate::{daemon, text::Lang};
use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, OnceLock,
    },
    time::Duration,
};
use windows_service::{
    define_windows_service,
    service::{
        ServiceAccess, ServiceControl, ServiceControlAccept, ServiceErrorControl, ServiceExitCode,
        ServiceInfo, ServiceStartType, ServiceState, ServiceStatus, ServiceType,
    },
    service_control_handler::{self, ServiceControlHandlerResult},
    service_dispatcher,
    service_manager::{ServiceManager, ServiceManagerAccess},
};

pub const NAME: &str = "IndieMesh";
const ACCOUNT: &str = r"NT AUTHORITY\LocalService";

/// Data folder of the service: `%ProgramData%\IndieMesh`.
pub fn data_dir() -> io::Result<PathBuf> {
    std::env::var_os("ProgramData")
        .filter(|v| !v.is_empty())
        .map(|p| PathBuf::from(p).join("IndieMesh"))
        .ok_or_else(|| io::Error::other("ProgramData is not set"))
}

fn err(e: windows_service::Error) -> io::Error {
    io::Error::other(e.to_string())
}

/// Registers the service (automatic start, LocalService) and starts it.
/// The data folder is made private to LocalService and the administrators.
pub fn install(exe: &Path, data: &Path) -> io::Result<()> {
    std::fs::create_dir_all(data)?;
    let status = Command::new("icacls")
        .arg(data)
        .args([
            "/inheritance:r",
            "/grant:r",
            &format!("{ACCOUNT}:(OI)(CI)F"),
        ])
        .args(["/grant:r", r"BUILTIN\Administrators:(OI)(CI)F"])
        .status()?;
    if !status.success() {
        return Err(io::Error::other("could not restrict the data folder"));
    }
    let manager = ServiceManager::local_computer(
        None::<&str>,
        ServiceManagerAccess::CONNECT | ServiceManagerAccess::CREATE_SERVICE,
    )
    .map_err(err)?;
    let info = ServiceInfo {
        name: OsString::from(NAME),
        display_name: OsString::from("IndieMesh node"),
        service_type: ServiceType::OWN_PROCESS,
        start_type: ServiceStartType::AutoStart,
        error_control: ServiceErrorControl::Normal,
        executable_path: exe.to_path_buf(),
        launch_arguments: vec![
            OsString::from("--data-dir"),
            data.as_os_str().to_owned(),
            OsString::from("run"),
            OsString::from("--service"),
        ],
        dependencies: vec![],
        account_name: Some(OsString::from(ACCOUNT)),
        account_password: None,
    };
    let service = manager
        .create_service(&info, ServiceAccess::CHANGE_CONFIG | ServiceAccess::START)
        .map_err(err)?;
    service
        .set_description("IndieMesh node: relays and bridges the IndieMesh network")
        .map_err(err)?;
    service.start::<OsString>(&[]).map_err(err)
}

fn open(access: ServiceAccess) -> io::Result<Option<windows_service::service::Service>> {
    let manager =
        ServiceManager::local_computer(None::<&str>, ServiceManagerAccess::CONNECT).map_err(err)?;
    match manager.open_service(NAME, access) {
        Ok(service) => Ok(Some(service)),
        Err(windows_service::Error::Winapi(e)) if e.raw_os_error() == Some(1060) => Ok(None),
        Err(e) => Err(err(e)),
    }
}

/// Stops and removes the service. The data folder is left alone.
pub fn uninstall() -> io::Result<()> {
    let Some(service) =
        open(ServiceAccess::QUERY_STATUS | ServiceAccess::STOP | ServiceAccess::DELETE)?
    else {
        return Ok(());
    };
    if service.query_status().map_err(err)?.current_state != ServiceState::Stopped {
        let _ = service.stop();
        for _ in 0..50 {
            if service.query_status().map_err(err)?.current_state == ServiceState::Stopped {
                break;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
    service.delete().map_err(err)
}

pub fn start() -> io::Result<()> {
    let service = open(ServiceAccess::START)?.ok_or_else(|| io::Error::other("not installed"))?;
    service.start::<OsString>(&[]).map_err(err)
}

pub fn stop() -> io::Result<()> {
    let service = open(ServiceAccess::STOP)?.ok_or_else(|| io::Error::other("not installed"))?;
    service.stop().map(|_| ()).map_err(err)
}

/// `None` when not installed.
pub fn is_running() -> io::Result<Option<bool>> {
    Ok(match open(ServiceAccess::QUERY_STATUS)? {
        None => None,
        Some(s) => Some(s.query_status().map_err(err)?.current_state == ServiceState::Running),
    })
}

static DATA: OnceLock<PathBuf> = OnceLock::new();

define_windows_service!(ffi_service_main, service_main);

/// Called by `indiemesh run --service`: hands the thread to the Service
/// Control Manager until the service stops.
pub fn dispatch(data: PathBuf) -> io::Result<()> {
    let _ = DATA.set(data);
    service_dispatcher::start(NAME, ffi_service_main).map_err(err)
}

fn status(state: ServiceState, accept: ServiceControlAccept, code: u32) -> ServiceStatus {
    ServiceStatus {
        service_type: ServiceType::OWN_PROCESS,
        current_state: state,
        controls_accepted: accept,
        exit_code: ServiceExitCode::Win32(code),
        checkpoint: 0,
        wait_hint: Duration::default(),
        process_id: None,
    }
}

fn service_main(_arguments: Vec<OsString>) {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let handler = move |control| match control {
        ServiceControl::Stop | ServiceControl::Shutdown => {
            flag.store(true, Ordering::Relaxed);
            ServiceControlHandlerResult::NoError
        }
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        _ => ServiceControlHandlerResult::NotImplemented,
    };
    let Ok(handle) = service_control_handler::register(NAME, handler) else {
        return;
    };
    let _ = handle.set_service_status(status(ServiceState::Running, ServiceControlAccept::STOP, 0));
    let result = match DATA.get() {
        Some(dir) => daemon::run(dir, Lang::from_env(), &stop, false),
        None => Err(io::Error::other("no data folder")),
    };
    let code = u32::from(result.is_err());
    let _ = handle.set_service_status(status(
        ServiceState::Stopped,
        ServiceControlAccept::empty(),
        code,
    ));
}
