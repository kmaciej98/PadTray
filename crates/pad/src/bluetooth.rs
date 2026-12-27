// SPDX-License-Identifier: Apache-2.0
//! Switching a Bluetooth pad off. The DualSense switches itself off when the host drops the Bluetooth connection,
//! so disconnecting it from the PC's side is all it takes.

use windows::Win32::Devices::Bluetooth::{
    BluetoothFindFirstRadio, BluetoothFindNextRadio, BluetoothFindRadioClose,
    BLUETOOTH_FIND_RADIO_PARAMS,
};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::IO::DeviceIoControl;

use crate::{Error, Result};

/// BTH_CTL(BTH_IOCTL_BASE + 0x03) from bthioctl.h: disconnect the device with the 8-byte address given as input.
const IOCTL_BTH_DISCONNECT_DEVICE: u32 = 0x0041_000C;

/// The address as Windows' BTH_ADDR, a 64-bit number with the first byte of the address most significant.
pub fn bth_addr(mac: [u8; 6]) -> u64 {
    mac.iter().fold(0u64, |v, &b| (v << 8) | u64::from(b))
}

/// Switches off the Bluetooth pad with this address by disconnecting it, trying every Bluetooth adapter until one
/// knows it. Needs no administrator rights.
pub fn turn_off(mac: [u8; 6]) -> Result<()> {
    let params = BLUETOOTH_FIND_RADIO_PARAMS {
        dwSize: size_of::<BLUETOOTH_FIND_RADIO_PARAMS>() as u32,
    };
    let mut radio = HANDLE::default();
    // SAFETY: params and radio are valid for the call; the find handle is closed below and every radio handle is closed
    // in the loop.
    let find = match unsafe { BluetoothFindFirstRadio(&params, &mut radio) } {
        Ok(find) => find,
        Err(_) => return Err(Error::NoBluetooth),
    };
    let addr = bth_addr(mac);
    let result = loop {
        // SAFETY: radio is an open handle; addr lives for the call and is exactly the 8 bytes the IOCTL takes.
        let done = unsafe {
            DeviceIoControl(
                radio,
                IOCTL_BTH_DISCONNECT_DEVICE,
                Some((&addr as *const u64).cast()),
                size_of::<u64>() as u32,
                None,
                0,
                None,
                None,
            )
        };
        // SAFETY: radio came from BluetoothFind*Radio and is not used after this.
        unsafe {
            let _ = CloseHandle(radio);
        }
        let error = match done {
            Ok(()) => break Ok(()),
            Err(e) => Error::Os {
                what: "IOCTL_BTH_DISCONNECT_DEVICE",
                code: (e.code().0 as u32) & 0xFFFF,
            },
        };
        // SAFETY: find is valid until closed below; radio receives a new handle.
        if unsafe { BluetoothFindNextRadio(find, &mut radio) }.is_err() {
            // The last adapter's error says the most: usually that it does not know the address.
            break Err(error);
        }
    };
    // SAFETY: find is valid and not used afterwards.
    unsafe {
        let _ = BluetoothFindRadioClose(find);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_byte_order() {
        // Windows shows a0:5a:5c:01:02:0f and takes 0x0000A05A5C01020F.
        assert_eq!(
            bth_addr([0xA0, 0x5A, 0x5C, 0x01, 0x02, 0x0F]),
            0x0000_A05A_5C01_020F
        );
    }
}
