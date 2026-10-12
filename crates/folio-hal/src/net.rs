//! Interface addresses through `getifaddrs(3)`. Works on Linux and macOS.

use std::ffi::CStr;
use std::net::Ipv4Addr;

/// The first IPv4 address of the named interface, if it has one.
pub fn interface_ipv4(iface: &str) -> Option<Ipv4Addr> {
    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs writes a list head into `head` on success.
    if unsafe { libc::getifaddrs(&mut head) } != 0 {
        return None;
    }

    let mut found = None;
    let mut cur = head;
    while !cur.is_null() {
        // SAFETY: `cur` is a node of the list returned by getifaddrs, which
        // stays valid until freeifaddrs.
        let ifa = unsafe { &*cur };
        if !ifa.ifa_addr.is_null() && !ifa.ifa_name.is_null() {
            // SAFETY: ifa_name is a NUL-terminated string owned by the list.
            let name = unsafe { CStr::from_ptr(ifa.ifa_name) };
            // SAFETY: ifa_addr is non-null (checked above).
            let family = unsafe { (*ifa.ifa_addr).sa_family } as libc::c_int;
            if name.to_bytes() == iface.as_bytes() && family == libc::AF_INET {
                // SAFETY: for AF_INET the address is a sockaddr_in.
                let sin = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_in) };
                // s_addr is in network byte order; to_ne_bytes gives the
                // bytes in memory order, which is the address order.
                found = Some(Ipv4Addr::from(sin.sin_addr.s_addr.to_ne_bytes()));
                break;
            }
        }
        // SAFETY: ifa_next is null or a valid node of the same list.
        cur = ifa.ifa_next;
    }

    // SAFETY: `head` came from getifaddrs and is freed exactly once.
    unsafe { libc::freeifaddrs(head) };
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_has_127_0_0_1() {
        let name = if cfg!(target_os = "macos") {
            "lo0"
        } else {
            "lo"
        };
        assert_eq!(interface_ipv4(name), Some(Ipv4Addr::new(127, 0, 0, 1)));
    }

    #[test]
    fn unknown_interface_is_none() {
        assert_eq!(interface_ipv4("folio-no-such-if0"), None);
    }
}
