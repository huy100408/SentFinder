use sentfinder_core::ConnectionMode;
use std::net::IpAddr;

/// Classify a remote transport address into a ConnectionMode.
pub fn classify_addr(is_relay: bool, ip: Option<IpAddr>) -> ConnectionMode {
    if is_relay {
        return ConnectionMode::EncryptedRelay;
    }
    match ip {
        None => ConnectionMode::EncryptedRelay,
        Some(ip) if is_private_or_local(ip) => ConnectionMode::DirectLan,
        Some(_) => ConnectionMode::DirectP2pWan,
    }
}

pub fn is_private_or_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_private() || v.is_loopback() || v.is_link_local(),
        IpAddr::V6(v) => {
            v.is_loopback()
                || v.is_unique_local()
                || (v.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    #[test]
    fn connection_mode_classification() {
        assert_eq!(
            classify_addr(true, Some(IpAddr::V4(Ipv4Addr::new(1, 2, 3, 4)))),
            ConnectionMode::EncryptedRelay
        );
        assert_eq!(
            classify_addr(false, Some(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 5)))),
            ConnectionMode::DirectLan
        );
        assert_eq!(
            classify_addr(false, Some(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)))),
            ConnectionMode::DirectLan
        );
        assert_eq!(
            classify_addr(false, Some(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)))),
            ConnectionMode::DirectLan
        );
        assert_eq!(
            classify_addr(false, Some(IpAddr::V4(Ipv4Addr::new(169, 254, 1, 1)))),
            ConnectionMode::DirectLan
        );
        assert_eq!(
            classify_addr(false, Some(IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8)))),
            ConnectionMode::DirectP2pWan
        );
        assert_eq!(
            classify_addr(
                false,
                Some(IpAddr::V6(Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 1)))
            ),
            ConnectionMode::DirectLan
        );
    }
}
