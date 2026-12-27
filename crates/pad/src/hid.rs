// SPDX-License-Identifier: Apache-2.0
//! The Windows HID calls: listing the HID devices, recognising a DualSense, and reading and writing it.
//!
//! One handle per pad, opened for overlapped I/O, so that a rumble report can be written and a feature report read
//! while a read waits for the next input report. That matters for exclusive access: with sharing off there can be no
//! second handle.

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_Device_Interface_ListW, CM_Get_Device_Interface_List_SizeW,
    CM_Get_Device_Interface_PropertyW, CM_Locate_DevNodeW, CM_Query_And_Remove_SubTreeW,
    CM_Setup_DevNode, CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_LOCATE_DEVNODE_NORMAL,
    CM_REMOVE_NO_RESTART, CM_SETUP_DEVNODE_READY, CONFIGRET, CR_BUFFER_SMALL, CR_SUCCESS,
};
use windows::Win32::Devices::HumanInterfaceDevice::{
    HidD_FreePreparsedData, HidD_GetAttributes, HidD_GetHidGuid, HidD_GetPreparsedData,
    HidD_GetSerialNumberString, HidP_GetCaps, HIDD_ATTRIBUTES, HIDP_CAPS, HIDP_STATUS_SUCCESS,
    PHIDP_PREPARSED_DATA,
};
use windows::Win32::Devices::Properties::DEVPKEY_Device_InstanceId;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_IO_PENDING, ERROR_SHARING_VIOLATION, GENERIC_READ, GENERIC_WRITE, HANDLE,
    WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAGS_AND_ATTRIBUTES, FILE_FLAG_OVERLAPPED,
    FILE_SHARE_MODE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentThread, SetEvent, SetThreadPriority, WaitForMultipleObjects,
    WaitForSingleObject, THREAD_PRIORITY_HIGHEST,
};
use windows::Win32::System::IO::{CancelIoEx, DeviceIoControl, GetOverlappedResult, OVERLAPPED};

use crate::{Error, Model, Result, Transport, VENDOR_SONY};

/// HID_OUT_CTL_CODE(100) from hidclass.h: read a feature report. Input and output buffer are the same, report id
/// first.
const IOCTL_HID_GET_FEATURE: u32 = 0x000B_0192;

/// Writes and feature reads that take longer than this are given up. The pad answers in milliseconds; a pad that
/// was switched off a moment ago may not answer at all.
const IO_TIMEOUT: Duration = Duration::from_secs(1);

/// A kernel handle that is closed when dropped.
pub struct Handle(HANDLE);

// SAFETY: a kernel handle is a number valid in the whole process; Windows allows using it from any thread.
unsafe impl Send for Handle {}
// SAFETY: as above; every call made with it is thread-safe on the Windows side.
unsafe impl Sync for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is owned by this value and closed only here.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// A manual-reset event.
pub struct Event(Handle);

impl Event {
    pub fn new() -> Result<Event> {
        // SAFETY: no attributes and no name; the returned handle is owned by the new value.
        let h = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }
            .map_err(|e| os("CreateEvent", e))?;
        Ok(Event(Handle(h)))
    }

    pub fn set(&self) {
        // SAFETY: the handle is a valid event for the lifetime of self.
        unsafe {
            let _ = SetEvent(self.0 .0);
        }
    }

    /// Waits until the event is set or the time has passed.
    pub fn wait(&self, timeout: Duration) {
        // SAFETY: the handle is a valid event for the lifetime of self.
        unsafe {
            WaitForSingleObject(
                self.raw(),
                timeout.as_millis().min(u128::from(u32::MAX - 1)) as u32,
            );
        }
    }

    fn raw(&self) -> HANDLE {
        self.0 .0
    }
}

fn os(what: &'static str, e: windows::core::Error) -> Error {
    // HRESULT_FROM_WIN32 keeps the Windows error code in the low 16 bits.
    Error::Os {
        what,
        code: (e.code().0 as u32) & 0xFFFF,
    }
}

/// Runs the calling thread before normal ones. The threads that carry input reports use it, so that a game that keeps
/// every core busy does not delay the pad's input by a scheduler time slice.
pub fn raise_priority() {
    // SAFETY: GetCurrentThread returns a pseudo handle that needs no closing; changing the own thread's priority has
    // no other preconditions.
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
    }
}

/// Device interface paths of all present HID devices.
pub fn paths() -> Result<Vec<String>> {
    // SAFETY: no arguments.
    let guid = unsafe { HidD_GetHidGuid() };
    // The list can grow between asking for its size and reading it; try again then.
    for _ in 0..5 {
        let mut len = 0u32;
        // SAFETY: len and guid outlive the call; no device id.
        let cr = unsafe {
            CM_Get_Device_Interface_List_SizeW(
                &mut len,
                &guid,
                PCWSTR::null(),
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
            )
        };
        if cr != CR_SUCCESS {
            return Err(Error::Os {
                what: "CM_Get_Device_Interface_List_Size",
                code: cr.0,
            });
        }
        let mut buf = vec![0u16; len as usize];
        // SAFETY: the buffer is as long as the slice says.
        let cr = unsafe {
            CM_Get_Device_Interface_ListW(
                &guid,
                PCWSTR::null(),
                &mut buf,
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
            )
        };
        if cr == CR_BUFFER_SMALL {
            continue;
        }
        if cr != CR_SUCCESS {
            return Err(Error::Os {
                what: "CM_Get_Device_Interface_List",
                code: cr.0,
            });
        }
        return Ok(buf
            .split(|&c| c == 0)
            .filter(|s| !s.is_empty())
            .map(String::from_utf16_lossy)
            .collect());
    }
    Err(Error::Os {
        what: "CM_Get_Device_Interface_List",
        code: CR_BUFFER_SMALL.0,
    })
}

/// Report lengths, report id included.
#[derive(Clone, Copy, Debug, Default)]
pub struct Caps {
    pub input: usize,
    pub output: usize,
    pub feature: usize,
}

/// What can be learnt about a HID device without talking to it.
#[derive(Clone, Debug)]
pub struct Probe {
    pub model: Model,
    pub transport: Transport,
    pub caps: Caps,
    pub mac: Option<[u8; 6]>,
}

/// Whether a path is worth opening at all: Sony's vendor id is part of the path of every DualSense.
pub fn may_be_sony(path: &str) -> bool {
    path.to_ascii_lowercase().contains("054c")
}

/// Recognises a DualSense. Opens the device without read or write access, which only asks Windows about it (the pad
/// may be switched off while it stays in the list) and never conflicts with a program that holds it exclusively.
pub fn probe(path: &str) -> Option<Probe> {
    if !may_be_sony(path) {
        return None;
    }
    let handle = open(
        path,
        0,
        FILE_SHARE_READ | FILE_SHARE_WRITE,
        FILE_FLAGS_AND_ATTRIBUTES(0),
    )
    .ok()?;
    let mut attrs = HIDD_ATTRIBUTES {
        Size: size_of::<HIDD_ATTRIBUTES>() as u32,
        ..Default::default()
    };
    // SAFETY: the handle is open and attrs is a valid, sized HIDD_ATTRIBUTES.
    if unsafe { HidD_GetAttributes(handle.0, &mut attrs) } == 0 || attrs.VendorID != VENDOR_SONY {
        return None;
    }
    let model = Model::from_product(attrs.ProductID)?;
    let caps = caps(&handle)?;
    // The C# version's rule, which matches what the pad declares: 64-byte input reports over USB, 78 over Bluetooth.
    if caps.input < 10 {
        return None;
    }
    let transport = if caps.input > 64 {
        Transport::Bluetooth
    } else {
        Transport::Usb
    };
    let mac = if transport == Transport::Bluetooth {
        serial(&handle).as_deref().and_then(mac_from_serial)
    } else {
        None
    };
    Some(Probe {
        model,
        transport,
        caps,
        mac,
    })
}

fn caps(handle: &Handle) -> Option<Caps> {
    let mut data = PHIDP_PREPARSED_DATA::default();
    // SAFETY: the handle is open; data receives a pointer that is freed below.
    if unsafe { HidD_GetPreparsedData(handle.0, &mut data) } == 0 {
        return None;
    }
    let mut caps = HIDP_CAPS::default();
    // SAFETY: data came from HidD_GetPreparsedData and is freed right after.
    let status = unsafe { HidP_GetCaps(data, &mut caps) };
    // SAFETY: data is valid and not used afterwards.
    unsafe { HidD_FreePreparsedData(data) };
    (status == HIDP_STATUS_SUCCESS).then_some(Caps {
        input: caps.InputReportByteLength.into(),
        output: caps.OutputReportByteLength.into(),
        feature: caps.FeatureReportByteLength.into(),
    })
}

fn serial(handle: &Handle) -> Option<String> {
    let mut buf = [0u16; 128];
    // SAFETY: the buffer is as large as the length given, in bytes.
    let ok = unsafe {
        HidD_GetSerialNumberString(handle.0, buf.as_mut_ptr().cast(), size_of_val(&buf) as u32)
    };
    if ok == 0 {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

/// Over Bluetooth Windows gives the pad's address as its serial number, as 12 hex digits, sometimes with separators.
pub fn mac_from_serial(serial: &str) -> Option<[u8; 6]> {
    let hex: String = serial
        .trim()
        .chars()
        .filter(|c| *c != ':' && *c != '-')
        .collect();
    if hex.len() != 12 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let value = u64::from_str_radix(&hex, 16).ok()?;
    let bytes = value.to_be_bytes();
    (value != 0).then(|| bytes[2..8].try_into().expect("six bytes"))
}

/// Feature report 0x09 starts with the pad's own address, least significant byte first, right after the report id.
pub const FEATURE_PAIRING: u8 = 0x09;

pub fn mac_from_pairing_report(report: &[u8]) -> Option<[u8; 6]> {
    if report.first() != Some(&FEATURE_PAIRING) {
        return None;
    }
    let mut mac: [u8; 6] = report.get(1..7)?.try_into().ok()?;
    mac.reverse();
    (mac != [0; 6]).then_some(mac)
}

/// Feature report 0x05 holds the motion sensor calibration. Reading it is what makes a Bluetooth pad switch to full
/// input reports, which carry the battery.
pub const FEATURE_CALIBRATION: u8 = 0x05;

fn open(
    path: &str,
    access: u32,
    share: FILE_SHARE_MODE,
    flags: FILE_FLAGS_AND_ATTRIBUTES,
) -> Result<Handle> {
    // SAFETY: the path is a valid wide string for the duration of the call; the handle is owned by the result.
    let h = unsafe {
        CreateFileW(
            &HSTRING::from(path),
            access,
            share,
            None,
            OPEN_EXISTING,
            flags,
            None,
        )
    };
    match h {
        Ok(h) => Ok(Handle(h)),
        Err(e) if (e.code().0 as u32) & 0xFFFF == ERROR_SHARING_VIOLATION.0 => Err(Error::InUse),
        Err(e) => Err(os("CreateFile", e)),
    }
}

/// After the device is back, somebody else has it if it could not be opened within this time.
const FIRST_WITHIN: Duration = Duration::from_millis(300);
/// For Windows to set the device up again. It takes a few milliseconds.
const BACK_WITHIN: Duration = Duration::from_secs(3);

/// Takes the device away from every program that has it open, and sets it up again, as if it had been unplugged for a few
/// milliseconds. Windows asks those programs first; if one refuses, nothing happens and this fails. Needs administrator
/// rights. The connection of a Bluetooth pad stays.
///
/// `taken_away` runs in between, when the device is gone and before it comes back.
fn restart(path: &str, taken_away: impl FnOnce()) -> Result<()> {
    let failed = |what, result: CONFIGRET| {
        if result == CR_SUCCESS {
            Ok(())
        } else {
            Err(Error::Os {
                what,
                code: result.0,
            })
        }
    };
    let id = HSTRING::from(instance(path)?);
    let mut device = 0;
    // SAFETY: the id is a valid string and `device` receives the result.
    failed("CM_Locate_DevNode", unsafe {
        CM_Locate_DevNodeW(&mut device, &id, CM_LOCATE_DEVNODE_NORMAL)
    })?;
    // SAFETY: `device` was found just now; who refused is not asked for.
    failed("CM_Query_And_Remove_SubTree", unsafe {
        CM_Query_And_Remove_SubTreeW(device, None, None, CM_REMOVE_NO_RESTART)
    })?;
    taken_away();
    let deadline = Instant::now() + BACK_WITHIN;
    loop {
        // SAFETY: as above; a removed device can be set up again with the same number.
        let result = unsafe { CM_Setup_DevNode(device, CM_SETUP_DEVNODE_READY) };
        // Leaving it removed would be worse than waiting: the pad would be missing until it is connected again.
        if result == CR_SUCCESS || Instant::now() >= deadline {
            return failed("CM_Setup_DevNode", result);
        }
        thread::sleep(Duration::from_millis(50));
    }
}

/// The id under which Windows knows the device behind an interface path.
fn instance(path: &str) -> Result<String> {
    let (mut kind, mut buffer) = (Default::default(), [0u8; 1024]);
    let mut length = buffer.len() as u32;
    // SAFETY: the path is a valid string, and the buffer is as long as `length` says.
    let result = unsafe {
        CM_Get_Device_Interface_PropertyW(
            &HSTRING::from(path),
            &DEVPKEY_Device_InstanceId,
            &mut kind,
            Some(buffer.as_mut_ptr()),
            &mut length,
            0,
        )
    };
    if result != CR_SUCCESS {
        return Err(Error::Os {
            what: "CM_Get_Device_Interface_Property",
            code: result.0,
        });
    }
    let text: Vec<u16> = buffer[..(length as usize).min(buffer.len())]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .take_while(|&c| c != 0)
        .collect();
    Ok(String::from_utf16_lossy(&text))
}

/// An open pad.
pub struct Device {
    handle: Handle,
    pub caps: Caps,
    /// Signals the end of a read. Only the reader thread reads, so one event serves every read; ReadFile resets it
    /// when it starts.
    read_done: Event,
}

pub enum Read {
    /// A report of this many bytes is in the buffer.
    Data(usize),
    /// The stop event was set.
    Stopped,
    /// The device is gone or broken.
    Failed,
}

impl Device {
    /// Opens the pad for reading and writing. Exclusive means without sharing: nobody else can open it for reading or
    /// writing while this handle lives, and it fails with [`Error::InUse`] if somebody has it open already.
    pub fn open(path: &str, caps: Caps, exclusive: bool) -> Result<Device> {
        let share = if exclusive {
            FILE_SHARE_MODE(0)
        } else {
            FILE_SHARE_READ | FILE_SHARE_WRITE
        };
        let handle = open(
            path,
            (GENERIC_READ | GENERIC_WRITE).0,
            share,
            FILE_FLAG_OVERLAPPED,
        )?;
        Ok(Device {
            handle,
            caps,
            read_done: Event::new()?,
        })
    }

    /// Opens the pad exclusively although other programs have it open: Windows itself always does, for Explorer and the
    /// Game Bar. It is taken away from all of them for a moment, and then the first to open it is this. Fails with
    /// [`Error::InUse`] if a program does not let go or was faster.
    pub fn open_first(path: &str, caps: Caps) -> Result<Device> {
        let (gone, back) = (AtomicBool::new(false), AtomicBool::new(false));
        thread::scope(|scope| {
            // Tries already while the device comes back: afterwards Windows tells everybody, and that is too late.
            let first = scope.spawn(|| {
                raise_priority();
                while !gone.load(Ordering::Acquire) {
                    if back.load(Ordering::Acquire) {
                        return None;
                    }
                    thread::sleep(Duration::from_micros(200));
                }
                let mut deadline = None;
                loop {
                    if let Ok(device) = Device::open(path, caps, true) {
                        return Some(device);
                    }
                    if back.load(Ordering::Acquire) {
                        let end = *deadline.get_or_insert_with(|| Instant::now() + FIRST_WITHIN);
                        if Instant::now() >= end {
                            return None;
                        }
                    }
                    thread::yield_now();
                }
            });
            let result = restart(path, || gone.store(true, Ordering::Release));
            back.store(true, Ordering::Release);
            // A panic there counts as not opened.
            let first = first.join().ok().flatten();
            match (result, first) {
                (_, Some(device)) => Ok(device),
                _ => Err(Error::InUse),
            }
        })
    }

    /// Opens the pad with sharing after it was exclusive, so that other programs find it again: they look for pads only
    /// when one is connected, so for them it is.
    pub fn open_and_announce(path: &str, caps: Caps) -> Result<Device> {
        // Without the rights for it the pad is shared anyway, only that others may not notice.
        let _ = restart(path, || {});
        let deadline = Instant::now() + BACK_WITHIN;
        loop {
            match Device::open(path, caps, false) {
                Err(_) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
                result => return result,
            }
        }
    }

    /// Waits for the next input report, or until `stop` is set.
    pub fn read(&self, buf: &mut [u8], stop: &Event) -> Read {
        let event = &self.read_done;
        let mut ov = OVERLAPPED {
            hEvent: event.raw(),
            ..Default::default()
        };
        // SAFETY: buf and ov stay alive and unmoved until the operation has completed: every path below either sees it
        // complete or cancels it and waits for the cancellation with GetOverlappedResult(wait = true).
        let started = unsafe { ReadFile(self.handle.0, Some(buf), None, Some(&mut ov)) };
        if let Err(e) = started {
            if (e.code().0 as u32) & 0xFFFF != ERROR_IO_PENDING.0 {
                return Read::Failed;
            }
        }
        // SAFETY: both handles are valid events.
        let woke = unsafe { WaitForMultipleObjects(&[event.raw(), stop.raw()], false, u32::MAX) };
        if woke != WAIT_OBJECT_0 {
            // Whatever woke the wait, the read may still be running into buf: cancel it and wait for it first.
            self.cancel(&ov);
            return if woke.0 == WAIT_OBJECT_0.0 + 1 {
                Read::Stopped
            } else {
                // The wait itself failed: nothing more can be read this way.
                Read::Failed
            };
        }
        let mut n = 0u32;
        // SAFETY: the operation has completed; ov is the one it was started with.
        match unsafe { GetOverlappedResult(self.handle.0, &ov, &mut n, false) } {
            Ok(()) => Read::Data(n as usize),
            Err(_) => Read::Failed,
        }
    }

    /// Writes an output report, padded with zeros to the length the pad declares.
    pub fn write(&self, report: &[u8]) -> Result<()> {
        if report.len() > self.caps.output {
            return Err(Error::ShortReport);
        }
        let mut data = report.to_vec();
        data.resize(self.caps.output, 0);
        let event = Event::new()?;
        let mut ov = OVERLAPPED {
            hEvent: event.raw(),
            ..Default::default()
        };
        // SAFETY: data and ov outlive the operation; finish() waits for it to complete or be cancelled.
        let started = unsafe { WriteFile(self.handle.0, Some(&data), None, Some(&mut ov)) };
        self.finish(started, &event, &ov, "WriteFile").map(|_| ())
    }

    /// Reads a feature report, report id first.
    pub fn feature(&self, id: u8) -> Result<Vec<u8>> {
        let mut data = vec![0u8; self.caps.feature.max(64)];
        data[0] = id;
        let event = Event::new()?;
        let mut ov = OVERLAPPED {
            hEvent: event.raw(),
            ..Default::default()
        };
        let len = data.len() as u32;
        let ptr = data.as_mut_ptr();
        // SAFETY: data and ov outlive the operation; finish() waits for it to complete or be cancelled. The buffer is
        // both input (report id) and output, as hidclass expects.
        let started = unsafe {
            DeviceIoControl(
                self.handle.0,
                IOCTL_HID_GET_FEATURE,
                Some(ptr.cast()),
                len,
                Some(ptr.cast()),
                len,
                None,
                Some(&mut ov),
            )
        };
        let n = self.finish(started, &event, &ov, "HidD_GetFeature")?;
        data.truncate(n.max(1));
        Ok(data)
    }

    fn finish(
        &self,
        started: windows::core::Result<()>,
        event: &Event,
        ov: &OVERLAPPED,
        what: &'static str,
    ) -> Result<usize> {
        if let Err(e) = started {
            if (e.code().0 as u32) & 0xFFFF != ERROR_IO_PENDING.0 {
                return Err(os(what, e));
            }
        }
        // SAFETY: the event is valid.
        let woke = unsafe { WaitForSingleObject(event.raw(), IO_TIMEOUT.as_millis() as u32) };
        if woke != WAIT_OBJECT_0 {
            // Timed out or the wait failed: either way the operation may still use the buffer until it is cancelled.
            self.cancel(ov);
            return Err(if woke == WAIT_TIMEOUT {
                Error::Timeout
            } else {
                Error::Os {
                    what: "WaitForSingleObject",
                    code: woke.0,
                }
            });
        }
        let mut n = 0u32;
        // SAFETY: the operation has completed; ov is the one it was started with.
        unsafe { GetOverlappedResult(self.handle.0, ov, &mut n, false) }
            .map_err(|e| os(what, e))?;
        Ok(n as usize)
    }

    /// Cancels one pending operation and waits until Windows is done with its buffer.
    fn cancel(&self, ov: &OVERLAPPED) {
        let mut n = 0u32;
        // SAFETY: ov belongs to an operation started on this handle; waiting makes sure it no longer runs.
        unsafe {
            let _ = CancelIoEx(self.handle.0, Some(ov));
            let _ = GetOverlappedResult(self.handle.0, ov, &mut n, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mac_from_serial_formats() {
        let expected = Some([0xA0, 0x5A, 0x5C, 0x01, 0x02, 0x0F]);
        assert_eq!(mac_from_serial("a05a5c01020f"), expected);
        assert_eq!(mac_from_serial("A0:5A:5C:01:02:0F"), expected);
        assert_eq!(mac_from_serial(" a0-5a-5c-01-02-0f "), expected);
        assert_eq!(mac_from_serial("000000000000"), None);
        assert_eq!(mac_from_serial("a05a5c01020"), None);
        assert_eq!(mac_from_serial("a05a5c01020g"), None);
        assert_eq!(mac_from_serial(""), None);
        assert_eq!(mac_from_serial("ąąąąąąąąąąąą"), None);
    }

    #[test]
    fn mac_from_feature_report() {
        let mut r = [0u8; 20];
        r[0] = 0x09;
        r[1..7].copy_from_slice(&[0x0F, 0x02, 0x01, 0x5C, 0x5A, 0xA0]);
        assert_eq!(
            mac_from_pairing_report(&r),
            Some([0xA0, 0x5A, 0x5C, 0x01, 0x02, 0x0F])
        );
        r[1..7].fill(0);
        assert_eq!(mac_from_pairing_report(&r), None);
        assert_eq!(mac_from_pairing_report(&r[..6]), None);
        r[0] = 0x05;
        assert_eq!(mac_from_pairing_report(&r), None);
    }

    #[test]
    fn a_device_that_is_not_there_is_not_touched() {
        let path = r"\\?\HID#VID_054C&PID_0CE6#nowhere#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert!(instance(path).is_err());
        let mut taken = false;
        assert!(restart(path, || taken = true).is_err());
        assert!(!taken);
        assert!(matches!(
            Device::open_first(path, Caps::default()),
            Err(Error::InUse)
        ));
    }

    #[test]
    fn devices_have_an_id() {
        // Any HID device will do: the PC that runs the tests may have none.
        if let Some(path) = paths().unwrap().first() {
            assert!(instance(path).unwrap().to_uppercase().starts_with("HID\\"));
        }
    }

    #[test]
    fn sony_paths() {
        assert!(may_be_sony(
            r"\\?\HID#VID_054C&PID_0CE6&MI_03#8&1a2b&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}"
        ));
        assert!(may_be_sony(
            r"\\?\HID#{00001124-0000-1000-8000-00805f9b34fb}_VID&0002054c_PID&0ce6#9&2f&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}"
        ));
        assert!(!may_be_sony(
            r"\\?\HID#VID_046D&PID_C52B&MI_00#7&1&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}"
        ));
    }
}
