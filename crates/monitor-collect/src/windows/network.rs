use std::collections::{HashMap, HashSet};
use std::ptr::{addr_of, null_mut};
use std::time::Instant;

use windows_sys::Win32::NetworkManagement::IpHelper::{
    FreeMibTable, GetIfTable2, GetIpInterfaceTable, IF_TYPE_SOFTWARE_LOOPBACK, MIB_IF_ROW2,
    MIB_IF_TABLE2, MIB_IPINTERFACE_ROW, MIB_IPINTERFACE_TABLE,
};
use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows_sys::Win32::Networking::WinSock::AF_UNSPEC;

use crate::{Device, Network, Snapshot};

// InterfaceAndOperStatusFlags bitfields from MIB_IF_ROW2.
const FILTER_INTERFACE: u8 = 1 << 1;
const ENDPOINT_INTERFACE: u8 = 1 << 7;

#[derive(Default)]
pub(super) struct Interfaces {
    previous: Option<(Instant, HashMap<u64, Octets>)>,
}

impl Interfaces {
    pub(super) fn sample(&mut self, snapshot: &mut Snapshot) {
        let ip_interfaces = ip_interface_indices();
        let Some(table) = MibTable::<MIB_IF_TABLE2>::get() else {
            return;
        };
        let now = Instant::now();
        let mut counters = HashMap::new();
        for (row, label) in named_interfaces(table.rows(), ip_interfaces.as_ref()) {
            let id = interface_id(row);
            snapshot
                .legacy_network_ids
                .insert(label.clone(), id.clone());
            if row.OperStatus != IfOperStatusUp {
                continue;
            }
            let luid = unsafe { row.InterfaceLuid.Value };
            let current = Octets {
                received: row.InOctets,
                sent: row.OutOctets,
            };
            counters.insert(luid, current);
            let metrics = self
                .previous
                .as_ref()
                .and_then(|(time, previous)| {
                    let interval = now.checked_duration_since(*time)?.as_secs_f64();
                    let previous = previous.get(&luid)?;
                    (interval > 0.0).then(|| current.rates_since(*previous, interval))
                })
                .unwrap_or_default();

            snapshot.networks.push(Device { id, label, metrics });
        }
        self.previous = Some((now, counters));
        snapshot
            .networks
            .sort_unstable_by(|left, right| left.label.cmp(&right.label));
    }
}

fn named_interfaces<'a>(
    rows: &'a [MIB_IF_ROW2],
    ip_interfaces: Option<&HashSet<u32>>,
) -> Vec<(&'a MIB_IF_ROW2, String)> {
    let mut rows: Vec<_> = rows
        .iter()
        .filter(|row| {
            row.Type != IF_TYPE_SOFTWARE_LOOPBACK
                && row.InterfaceAndOperStatusFlags._bitfield
                    & (FILTER_INTERFACE | ENDPOINT_INTERFACE)
                    == 0
                && ip_interfaces.is_none_or(|indices| indices.contains(&row.InterfaceIndex))
        })
        .collect();
    rows.sort_unstable_by_key(|row| row.InterfaceIndex);

    // Include offline interfaces when matching the names saved by earlier versions.
    let mut names = HashMap::<String, u32>::new();
    rows.into_iter()
        .map(|row| {
            let mut name = wide_string(&row.Description);
            if name.is_empty() {
                name = wide_string(&row.Alias);
            }
            if name.is_empty() {
                name = format!("Interface {}", row.InterfaceIndex);
            }
            let name = performance_name(&name);
            let duplicate = names.entry(name.clone()).or_default();
            let label = if *duplicate == 0 {
                name
            } else {
                format!("{name}#{duplicate}")
            };
            *duplicate += 1;
            (row, label)
        })
        .collect()
}

fn interface_id(row: &MIB_IF_ROW2) -> String {
    let guid = row.InterfaceGuid;
    format!(
        "windows-if:{:08x}{:04x}{:04x}{:016x}",
        guid.data1,
        guid.data2,
        guid.data3,
        u64::from_be_bytes(guid.data4)
    )
}

struct MibTable<T>(*mut T);

impl MibTable<MIB_IF_TABLE2> {
    fn get() -> Option<Self> {
        let mut table = null_mut();
        if unsafe { GetIfTable2(&mut table) } != 0 || table.is_null() {
            return None;
        }
        Some(Self(table))
    }

    fn rows(&self) -> &[MIB_IF_ROW2] {
        // GetIfTable2 returns NumEntries contiguous rows starting at the aligned Table field.
        unsafe {
            std::slice::from_raw_parts(
                addr_of!((*self.0).Table).cast(),
                (*self.0).NumEntries as usize,
            )
        }
    }
}

impl<T> Drop for MibTable<T> {
    fn drop(&mut self) {
        unsafe { FreeMibTable(self.0.cast()) };
    }
}

fn ip_interface_indices() -> Option<HashSet<u32>> {
    let mut table: *mut MIB_IPINTERFACE_TABLE = null_mut();
    if unsafe { GetIpInterfaceTable(AF_UNSPEC, &mut table) } != 0 || table.is_null() {
        return None;
    }
    let table = MibTable(table);
    // IPv4 and IPv6 can report the same index. Keeping only IP-facing interfaces
    // prevents the underlying WAN miniports from appearing as separate adapters.
    let rows = unsafe {
        std::slice::from_raw_parts(
            addr_of!((*table.0).Table).cast::<MIB_IPINTERFACE_ROW>(),
            (*table.0).NumEntries as usize,
        )
    };
    Some(rows.iter().map(|row| row.InterfaceIndex).collect())
}

#[derive(Clone, Copy)]
struct Octets {
    received: u64,
    sent: u64,
}

impl Octets {
    fn rates_since(self, previous: Self, interval: f64) -> Network {
        Network {
            upload_bytes_per_second: self
                .sent
                .checked_sub(previous.sent)
                .map(|bytes| bytes as f64 / interval),
            download_bytes_per_second: self
                .received
                .checked_sub(previous.received)
                .map(|bytes| bytes as f64 / interval),
        }
    }
}

fn wide_string(value: &[u16]) -> String {
    let end = value
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(value.len());
    String::from_utf16_lossy(&value[..end])
}

fn performance_name(description: &str) -> String {
    // Preserve name-based filters saved by the former Network Interface counters.
    description
        .chars()
        .map(|ch| match ch {
            '(' => '[',
            ')' => ']',
            '/' | '\\' | '#' => '_',
            ch => ch,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{Octets, interface_id, named_interfaces, performance_name};
    use windows_sys::Win32::NetworkManagement::IpHelper::MIB_IF_ROW2;
    use windows_sys::Win32::NetworkManagement::Ndis::{IfOperStatusDown, IfOperStatusUp};

    #[test]
    fn same_name_interfaces_keep_distinct_ids_when_another_goes_offline() {
        let adapter = |index, guid, status| {
            let mut row = MIB_IF_ROW2 {
                InterfaceIndex: index,
                OperStatus: status,
                ..Default::default()
            };
            row.InterfaceGuid.data1 = guid;
            row.Description[0] = u16::from(b'A');
            row
        };
        let mut rows = [
            adapter(1, 10, IfOperStatusUp),
            adapter(2, 20, IfOperStatusUp),
        ];
        let second_id = interface_id(&rows[1]);
        assert_ne!(interface_id(&rows[0]), second_id);
        assert_eq!(named_interfaces(&rows, None)[1].1, "A#1");
        rows[0].OperStatus = IfOperStatusDown;
        let named = named_interfaces(&rows, None);
        assert_eq!(named[1].1, "A#1");
        assert_eq!(interface_id(named[1].0), second_id);
        assert_eq!(
            interface_id(named_interfaces(&rows[1..], None)[0].0),
            second_id
        );
    }

    #[test]
    fn network_rate_uses_elapsed_time_and_ignores_a_reset_counter() {
        let previous = Octets {
            received: 1200,
            sent: 300,
        };
        let current = Octets {
            received: 100,
            sent: 650,
        };
        let rates = current.rates_since(previous, 2.5);
        assert_eq!(rates.download_bytes_per_second, None);
        assert_eq!(rates.upload_bytes_per_second, Some(140.0));
        assert_eq!(
            performance_name("Intel(R) Wireless #2"),
            "Intel[R] Wireless _2"
        );
    }
}
