//! Received and sent bytes of every network interface.

use std::collections::BTreeMap;

/// Received and sent bytes of each interface since it came up, by interface name
pub type InterfaceBytes = BTreeMap<String, (u64, u64)>;

/// Reads the byte counters of the network interfaces
#[derive(Debug, Default)]
pub struct NetworkReader {
    #[cfg(not(target_os = "macos"))]
    networks: sysinfo::Networks,
}

impl NetworkReader {
    /// The counters now; empty when the system does not give them.
    #[cfg(not(target_os = "macos"))]
    pub fn read(&mut self) -> InterfaceBytes {
        self.networks.refresh(true);
        self.networks
            .iter()
            .map(|(name, data)| {
                (
                    name.clone(),
                    (data.total_received(), data.total_transmitted()),
                )
            })
            .collect()
    }

    /// The counters now; empty when the system does not give them.
    ///
    /// One `sysctl` returns every interface with its name. `sysinfo` asks for each
    /// name and lists all addresses again for it, which costs about 1 ms per sample.
    #[cfg(target_os = "macos")]
    pub fn read(&mut self) -> InterfaceBytes {
        let mut mib = [
            libc::CTL_NET,
            libc::PF_LINK,
            libc::NETLINK_GENERIC,
            libc::IFMIB_IFALLDATA,
            0,
            libc::IFDATA_GENERAL,
        ];
        let row = std::mem::size_of::<libc::ifmibdata>();
        let mut size = 0;
        // SAFETY: a null buffer asks only for the size, which goes into `size`.
        let asked = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                mib.len() as _,
                std::ptr::null_mut(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        if asked != 0 {
            return InterfaceBytes::new();
        }
        // Room for interfaces that come up between the two calls.
        let mut rows = Vec::<libc::ifmibdata>::with_capacity(size / row + 4);
        size = rows.capacity() * row;
        // SAFETY: `size` is the size of the buffer in bytes, and the kernel writes at
        // most that much and puts the written size into it.
        let read = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                mib.len() as _,
                rows.as_mut_ptr().cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        if read != 0 {
            return InterfaceBytes::new();
        }
        // SAFETY: the kernel filled `size` bytes with whole rows of plain integers.
        unsafe { rows.set_len(size / row) };
        rows.iter()
            .map(|row| {
                let name = row
                    .ifmd_name
                    .iter()
                    .take_while(|&&byte| byte != 0)
                    .map(|&byte| byte as u8)
                    .collect::<Vec<_>>();
                let data = row.ifmd_data;
                (
                    String::from_utf8_lossy(&name).into_owned(),
                    (data.ifi_ibytes, data.ifi_obytes),
                )
            })
            .collect()
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::net::UdpSocket;

    #[test]
    fn bytes_sent_over_loopback_show_in_its_counters() {
        let mut reader = NetworkReader::default();
        let (received_before, sent_before) = reader.read()["lo0"];
        let receiver = UdpSocket::bind("127.0.0.1:0").unwrap();
        let sender = UdpSocket::bind("127.0.0.1:0").unwrap();
        for _ in 0..8 {
            sender
                .send_to(&[7; 4096], receiver.local_addr().unwrap())
                .unwrap();
            receiver.recv(&mut [0; 4096]).unwrap();
        }
        let (received, sent) = reader.read()["lo0"];
        assert!(received - received_before >= 8 * 4096);
        assert!(sent - sent_before >= 8 * 4096);
    }
}
