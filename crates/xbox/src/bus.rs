// SPDX-License-Identifier: Apache-2.0
//! Talking to ViGEmBus: finding it, and the requests that plug controllers in and out and carry their state.
//!
//! The numbers and layouts are the driver's public interface, from `ViGEm/km/BusShared.h` and `ViGEm/Common.h` of its
//! client library (<https://github.com/nefarius/ViGEmClient>, MIT). Each request is a device control code with a small
//! structure that starts with its own size and the number of the controller. All numbers are little-endian.

use std::{
    fs::{File, OpenOptions},
    io,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::Path,
    thread,
    time::{Duration, Instant},
};

use windows::{
    core::{GUID, HSTRING, PCWSTR},
    Win32::{
        Devices::DeviceAndDriverInstallation::{
            CM_Get_Device_Interface_ListW, CM_Get_Device_Interface_List_SizeW,
            CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CR_BUFFER_SMALL, CR_SUCCESS,
        },
        Foundation::{
            CloseHandle, ERROR_INVALID_PARAMETER, ERROR_IO_PENDING, HANDLE, WAIT_OBJECT_0,
            WAIT_TIMEOUT,
        },
        Storage::FileSystem::{
            GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, FILE_FLAG_OVERLAPPED,
            FILE_SHARE_READ, FILE_SHARE_WRITE, VS_FIXEDFILEINFO,
        },
        System::{
            SystemInformation::GetSystemDirectoryW,
            Threading::{CreateEventW, SetEvent, WaitForMultipleObjects, INFINITE},
            IO::{CancelIoEx, DeviceIoControl, GetOverlappedResult, OVERLAPPED},
        },
    },
};

use crate::{Error, Result, Version, XboxInput};

/// GUID_DEVINTERFACE_BUSENUM_VIGEM.
const INTERFACE: GUID = GUID::from_u128(0x96E42B22_F5E9_42F8_B043_ED0F932F014F);

/// VIGEM_COMMON_VERSION. The driver compares it with its own and refuses clients it does not fit, so this, and not the
/// version number of the driver, says whether PadTray can work with a driver, be it older or newer than the one it brings.
const INTERFACE_VERSION: u32 = 1;

/// The oldest driver that does not need to be updated. Earlier ones work, but have known problems. Before 1.17 the driver
/// did not know `WAIT_READY`, and answered `PLUG_IN` only when the controller was ready.
const CURRENT: Version = Version([1, 21, 442, 0]);

/// The numbers of controllers that the client library uses, too.
pub const NUMBERS: std::ops::RangeInclusive<u32> = 1..=16;

const WRITE: u32 = 2;
const READ_WRITE: u32 = 3;

/// CTL_CODE(FILE_DEVICE_BUS_EXTENDER, function, METHOD_BUFFERED, access).
const fn control_code(function: u32, access: u32) -> u32 {
    (0x2A << 16) | (access << 14) | (function << 2)
}

const PLUG_IN: u32 = control_code(0x801, WRITE);
const UNPLUG: u32 = control_code(0x802, WRITE);
const CHECK_VERSION: u32 = control_code(0x803, WRITE);
const WAIT_READY: u32 = control_code(0x804, WRITE);
const NEXT_OUTPUT: u32 = control_code(0xA01, READ_WRITE);
const SUBMIT: u32 = control_code(0xA02, WRITE);
const USER_INDEX: u32 = control_code(0xA07, READ_WRITE);

/// Requests that the driver answers at once. After that they are cancelled, which a driver that hangs could ignore.
const QUICK: Duration = Duration::from_secs(5);
/// Windows sets the device up, the first time also its driver.
const READY_TIMEOUT: Duration = Duration::from_secs(15);
/// The driver itself waits only a second for Windows and then says that the controller failed, so it is asked again. Right
/// after its answer it still cleans up, and must not be asked in that moment.
const READY_AGAIN: Duration = Duration::from_millis(200);

/// A Windows error code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Code(pub u32);

impl From<Code> for io::Error {
    fn from(code: Code) -> Self {
        io::Error::from_raw_os_error(code.0 as i32)
    }
}

/// What games do with the controller, as the driver reports it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Feedback {
    pub big: u8,
    pub small: u8,
    /// 0 to 3. Something else until Windows has given the controller a place.
    pub place: u8,
}

/// A manual-reset event.
pub struct Event(HANDLE);

// SAFETY: A kernel handle is a number valid in the whole process, and Windows allows its use from any thread.
unsafe impl Send for Event {}
// SAFETY: As above.
unsafe impl Sync for Event {}

impl Event {
    pub fn new() -> io::Result<Self> {
        // SAFETY: No attributes and no name; the handle belongs to the new value.
        Ok(Self(unsafe {
            CreateEventW(None, true, false, PCWSTR::null())
        }?))
    }

    pub fn set(&self) {
        // SAFETY: The handle is a valid event for as long as `self` lives.
        let _ = unsafe { SetEvent(self.0) };
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: Owned by this value and closed only here.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// An open connection to the driver. The controllers plugged in through it disappear when it is closed, also when the
/// process crashes.
pub struct Bus {
    device: File,
}

impl Bus {
    /// Finds the driver and checks that it understands us.
    pub fn open() -> Result<Self> {
        let paths = interfaces()?;
        let mut problem = None;
        for path in &paths {
            let device = OpenOptions::new()
                .read(true)
                .write(true)
                .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
                .custom_flags(FILE_FLAG_OVERLAPPED.0)
                .open(path);
            let bus = match device {
                Ok(device) => Self { device },
                Err(e) => {
                    problem.get_or_insert(format!("it cannot be opened: {e}"));
                    continue;
                }
            };
            match bus.send(CHECK_VERSION, &mut words(&[8, INTERFACE_VERSION])) {
                Ok(()) => return Ok(bus),
                Err(code) => {
                    problem.get_or_insert(format!(
                        "it does not fit this version of PadTray: {}",
                        io::Error::from(code)
                    ));
                }
            }
        }
        Err(problem.map_or(Error::DriverMissing, Error::DriverBroken))
    }

    /// Plugs a controller in under the lowest free number and waits until Windows has set it up.
    pub fn plug_in(&self) -> Result<u32> {
        let number = lowest_free(|number| {
            let mut request = plug_in(number);
            self.request(PLUG_IN, &mut request, false, None, Some(READY_TIMEOUT))
        })?;
        until_ready(
            || self.send(WAIT_READY, &mut words(&[8, number])),
            READY_TIMEOUT,
        )
        .map_err(|code| {
            let _ = self.unplug(number);
            Error::NotReady(io::Error::from(code).to_string())
        })?;
        Ok(number)
    }

    pub fn unplug(&self, number: u32) -> Result<(), Code> {
        self.send(UNPLUG, &mut words(&[8, number]))
    }

    /// Hands a new state to Windows. ERROR_NO_MORE_ITEMS means that Windows has not asked for one since the last: the
    /// driver forgets this state then, and it has to be sent again.
    pub fn submit(&self, number: u32, input: &XboxInput) -> Result<(), Code> {
        self.send(SUBMIT, &mut submit(number, input))
    }

    /// Waits until a game changes rumble or lights, or `stop` is set.
    pub fn next_feedback(&self, number: u32, stop: &Event) -> Result<Feedback, Code> {
        let mut buffer = words(&[12, number, 0]);
        self.request(NEXT_OUTPUT, &mut buffer, true, Some(stop), None)?;
        Ok(Feedback {
            big: buffer[8],
            small: buffer[9],
            place: buffer[10],
        })
    }

    /// The place in XInput, 0 to 3, or an error if there is none. For the test tool.
    pub fn user_index(&self, number: u32) -> Result<u32, Code> {
        let mut buffer = words(&[12, number, 0]);
        self.request(USER_INDEX, &mut buffer, true, None, Some(QUICK))?;
        Ok(u32::from_le_bytes([
            buffer[8], buffer[9], buffer[10], buffer[11],
        ]))
    }

    fn send(&self, code: u32, buffer: &mut [u8]) -> Result<(), Code> {
        self.request(code, buffer, false, None, Some(QUICK))
    }

    /// Sends a request and waits for the answer. `answers`: it is written into the same buffer.
    fn request(
        &self,
        code: u32,
        buffer: &mut [u8],
        answers: bool,
        stop: Option<&Event>,
        limit: Option<Duration>,
    ) -> Result<(), Code> {
        let device = HANDLE(self.device.as_raw_handle());
        let done = Event::new().map_err(|e| Code(e.raw_os_error().unwrap_or(0) as u32))?;
        let mut overlapped = OVERLAPPED {
            hEvent: done.0,
            ..Default::default()
        };
        let (data, length) = (buffer.as_mut_ptr(), buffer.len() as u32);
        // SAFETY: The buffer and `overlapped` live until the request has ended: every way out below waits for that,
        // after cancelling it if necessary.
        let started = unsafe {
            DeviceIoControl(
                device,
                code,
                Some(data.cast_const().cast()),
                length,
                answers.then_some(data.cast()),
                if answers { length } else { 0 },
                None,
                Some(&mut overlapped),
            )
        };
        match started {
            Ok(()) => return Ok(()),
            Err(e) if code_of(&e) == Code(ERROR_IO_PENDING.0) => {}
            Err(e) => return Err(code_of(&e)),
        }
        let handles = [done.0, stop.map_or(done.0, |stop| stop.0)];
        let count = if stop.is_some() { 2 } else { 1 };
        let limit = limit.map_or(INFINITE, |limit| limit.as_millis() as u32);
        // SAFETY: Both are valid events for the length of the call.
        let woken = unsafe { WaitForMultipleObjects(&handles[..count], false, limit) };
        if woken != WAIT_OBJECT_0 {
            debug_assert!(woken == WAIT_TIMEOUT || woken.0 == WAIT_OBJECT_0.0 + 1);
            // SAFETY: `overlapped` belongs to a request on this handle. It may have ended just now, which is fine.
            let _ = unsafe { CancelIoEx(device, Some(&overlapped)) };
        }
        let mut transferred = 0;
        // SAFETY: Waits until the driver has let go of the buffer and of `overlapped`.
        match unsafe { GetOverlappedResult(device, &overlapped, &mut transferred, true) } {
            Ok(()) => Ok(()),
            Err(e) => Err(code_of(&e)),
        }
    }
}

/// Tries the numbers in order. The driver refuses one that is in use, maybe by another program, as an invalid parameter.
fn lowest_free(mut plug_in: impl FnMut(u32) -> Result<(), Code>) -> Result<u32> {
    for number in NUMBERS {
        match plug_in(number) {
            Ok(()) => return Ok(number),
            Err(Code(code)) if code == ERROR_INVALID_PARAMETER.0 => {}
            Err(code) => return Err(io::Error::from(code).into()),
        }
    }
    Err(Error::TooManyControllers)
}

/// Asks until the controller is ready, and gives up after `limit` with the last answer.
fn until_ready(mut ask: impl FnMut() -> Result<(), Code>, limit: Duration) -> Result<(), Code> {
    let deadline = Instant::now() + limit;
    loop {
        match ask() {
            Ok(()) => return Ok(()),
            // A driver before 1.17 does not know the question, and had the controller ready already.
            Err(Code(code)) if code == ERROR_INVALID_PARAMETER.0 => return Ok(()),
            Err(code) if Instant::now() >= deadline => return Err(code),
            Err(_) => thread::sleep(READY_AGAIN),
        }
    }
}

fn code_of(error: &windows::core::Error) -> Code {
    // HRESULT_FROM_WIN32 keeps the Windows error code in the low 16 bits.
    Code(error.code().0 as u32 & 0xFFFF)
}

fn words(values: &[u32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

/// VIGEM_PLUGIN_TARGET: size, number, kind (0 is an Xbox 360 controller with a cable), and two 16-bit ids, where 0 stands
/// for those of Microsoft's controller.
fn plug_in(number: u32) -> Vec<u8> {
    words(&[16, number, 0, 0])
}

/// XUSB_SUBMIT_REPORT: size, number, and an XUSB_REPORT.
fn submit(number: u32, input: &XboxInput) -> [u8; 20] {
    let mut buffer = [0; 20];
    buffer[..4].copy_from_slice(&20u32.to_le_bytes());
    buffer[4..8].copy_from_slice(&number.to_le_bytes());
    buffer[8..10].copy_from_slice(&input.buttons.to_le_bytes());
    buffer[10] = input.left_trigger;
    buffer[11] = input.right_trigger;
    let sticks = [
        input.thumb_lx,
        input.thumb_ly,
        input.thumb_rx,
        input.thumb_ry,
    ];
    for (place, value) in buffer[12..].as_chunks_mut::<2>().0.iter_mut().zip(sticks) {
        *place = value.to_le_bytes();
    }
    buffer
}

/// The paths of the driver's device. There is one, or none without the driver.
fn interfaces() -> Result<Vec<String>> {
    let failed = |code| Error::Io(io::Error::other(format!("listing devices failed: {code}")));
    // The list can grow between asking for its size and reading it; try again then.
    for _ in 0..5 {
        let mut length = 0;
        // SAFETY: Both pointers are valid for the call; no device id.
        let result = unsafe {
            CM_Get_Device_Interface_List_SizeW(
                &mut length,
                &INTERFACE,
                PCWSTR::null(),
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
            )
        };
        if result != CR_SUCCESS {
            return Err(failed(result.0));
        }
        let mut list = vec![0u16; length as usize];
        // SAFETY: The buffer is valid for the call, which gets its length from the slice.
        let result = unsafe {
            CM_Get_Device_Interface_ListW(
                &INTERFACE,
                PCWSTR::null(),
                &mut list,
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
            )
        };
        match result {
            CR_SUCCESS => {
                // Strings that end with zero, one after the other, and an empty one at the end.
                return Ok(list
                    .split(|&c| c == 0)
                    .filter(|path| !path.is_empty())
                    .map(String::from_utf16_lossy)
                    .collect());
            }
            CR_BUFFER_SMALL => {}
            other => return Err(failed(other.0)),
        }
    }
    Err(failed(CR_BUFFER_SMALL.0))
}

/// The driver on this PC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DriverStatus {
    Missing,
    /// It answers and fits. `outdated`: it works, but a newer one has fixed problems.
    Installed {
        version: Option<Version>,
        outdated: bool,
    },
    /// It is there, but cannot be used. The reason is for the log and the details, in English.
    Broken {
        reason: String,
    },
}

/// Asks the driver itself. What is installed according to files or the registry does not matter.
pub fn driver_status() -> DriverStatus {
    match Bus::open() {
        Ok(_) => {
            let version = file_version(&system_folder().join(r"drivers\ViGEmBus.sys"));
            DriverStatus::Installed {
                version,
                outdated: version.is_some_and(|version| version < CURRENT),
            }
        }
        Err(Error::DriverMissing) => DriverStatus::Missing,
        Err(Error::DriverBroken(reason)) => DriverStatus::Broken { reason },
        Err(e) => DriverStatus::Broken {
            reason: e.to_string(),
        },
    }
}

fn system_folder() -> std::path::PathBuf {
    let mut buffer = [0; 260];
    // SAFETY: The buffer is valid for the call, which gets its length from the slice.
    let length = unsafe { GetSystemDirectoryW(Some(&mut buffer)) } as usize;
    String::from_utf16_lossy(&buffer[..length.min(buffer.len())]).into()
}

/// The file version from the version resource.
fn file_version(path: &Path) -> Option<Version> {
    let name = HSTRING::from(path.as_os_str());
    // SAFETY: The name is valid for the call.
    let size = unsafe { GetFileVersionInfoSizeW(&name, None) };
    if size == 0 {
        return None;
    }
    let mut data = vec![0u8; size as usize];
    // SAFETY: `data` is as large as Windows asked for.
    unsafe { GetFileVersionInfoW(&name, None, size, data.as_mut_ptr().cast()) }.ok()?;
    let (mut info, mut length) = (std::ptr::null_mut(), 0);
    // SAFETY: `data` holds the version resource. "\" asks for its fixed part, to which `info` points afterwards, inside
    // `data`.
    let found = unsafe {
        VerQueryValueW(
            data.as_ptr().cast(),
            &HSTRING::from(r"\"),
            &mut info,
            &mut length,
        )
    };
    if !found.as_bool() || info.is_null() || (length as usize) < size_of::<VS_FIXEDFILEINFO>() {
        return None;
    }
    // SAFETY: Windows says that this many bytes are there; read_unaligned does not depend on the alignment.
    let fixed = unsafe { info.cast::<VS_FIXEDFILEINFO>().read_unaligned() };
    let (high, low) = (fixed.dwFileVersionMS, fixed.dwFileVersionLS);
    Some(Version([
        high >> 16,
        high & 0xFFFF,
        low >> 16,
        low & 0xFFFF,
    ]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::button;

    #[test]
    fn control_codes_follow_the_header() {
        // Worked out by hand from BusShared.h.
        assert_eq!(PLUG_IN, 0x002A_A004);
        assert_eq!(UNPLUG, 0x002A_A008);
        assert_eq!(CHECK_VERSION, 0x002A_A00C);
        assert_eq!(WAIT_READY, 0x002A_A010);
        assert_eq!(NEXT_OUTPUT, 0x002A_E804);
        assert_eq!(SUBMIT, 0x002A_A808);
        assert_eq!(USER_INDEX, 0x002A_E81C);
    }

    #[test]
    fn layouts_follow_the_header() {
        assert_eq!(
            plug_in(3),
            [16, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
        );
        let input = XboxInput {
            buttons: button::A | button::DPAD_UP,
            left_trigger: 1,
            right_trigger: 255,
            thumb_lx: -32768,
            thumb_ly: 32767,
            thumb_rx: 0x0102,
            thumb_ry: -1,
        };
        assert_eq!(
            submit(2, &input),
            [
                20, 0, 0, 0, 2, 0, 0, 0, 0x01, 0x10, 1, 255, 0x00, 0x80, 0xFF, 0x7F, 0x02, 0x01,
                0xFF, 0xFF
            ]
        );
    }

    #[test]
    fn numbers_in_use_are_skipped() {
        let refused = Code(ERROR_INVALID_PARAMETER.0);
        let number = lowest_free(|n| if n < 3 { Err(refused) } else { Ok(()) });
        assert_eq!(number.unwrap(), 3);
        assert!(matches!(
            lowest_free(|_| Err(refused)),
            Err(Error::TooManyControllers)
        ));
        let mut tries = 0;
        let gone = lowest_free(|_| {
            tries += 1;
            Err(Code(2))
        });
        assert!(matches!(gone, Err(Error::Io(_))));
        assert_eq!(tries, 1, "other errors end it");
    }

    #[test]
    fn waiting_for_windows_goes_on_after_the_drivers_own_limit() {
        // ERROR_GEN_FAILURE or something like it, after a second each.
        let mut answers = vec![Ok(()), Err(Code(31)), Err(Code(55)), Err(Code(31))];
        let ready = until_ready(|| answers.pop().unwrap(), Duration::from_secs(10));
        assert_eq!((ready, answers.len()), (Ok(()), 0));
        let old_driver = || Err(Code(ERROR_INVALID_PARAMETER.0));
        assert_eq!(until_ready(old_driver, Duration::ZERO), Ok(()));
        assert_eq!(until_ready(|| Err(Code(31)), Duration::ZERO), Err(Code(31)));
    }

    #[test]
    fn asking_for_the_driver_always_works() {
        // Whether it is there depends on the PC.
        match driver_status() {
            DriverStatus::Missing => assert!(matches!(Bus::open(), Err(Error::DriverMissing))),
            DriverStatus::Installed { version, .. } => assert!(version.is_some()),
            DriverStatus::Broken { reason } => assert!(!reason.is_empty()),
        }
    }

    #[test]
    fn versions_of_files() {
        let kernel = system_folder().join("kernel32.dll");
        assert!(file_version(&kernel).unwrap() >= Version([6, 0, 0, 0]));
        assert_eq!(file_version(Path::new(r"C:\does not exist.sys")), None);
    }
}
