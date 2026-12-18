//! Regras de endereço: o BestaFeraVRL só conversa dentro da rede local.

use core::net::IpAddr;

/// Porta UDP padrão do vídeo.
pub const PORTA_VIDEO_PADRAO: u16 = 9944;

/// `true` se `ip` é de rede local: privada (10/8, 172.16/12, 192.168/16),
/// loopback ou link-local, em IPv4 ou IPv6 (fc00::/7 e fe80::/10).
///
/// Endereço público nunca passa: o servidor recusa mandar vídeo para a internet
/// e o óculos ignora pacotes que vêm de fora da rede local.
#[must_use]
pub fn endereco_local(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_loopback() || v4.is_link_local(),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => endereco_local(&IpAddr::V4(v4)),
            None => v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local(),
        },
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod testes {
    use super::*;

    #[test]
    fn aceita_rede_local() {
        for ip in [
            "192.168.0.10",
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.255",
            "127.0.0.1",
            "169.254.1.1",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:192.168.1.5",
        ] {
            assert!(endereco_local(&ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn recusa_internet() {
        for ip in [
            "8.8.8.8",
            "172.32.0.1",
            "100.64.0.1",
            "0.0.0.0",
            "255.255.255.255",
            "224.0.0.1",
            "2001:4860::8888",
            "::",
            "::ffff:8.8.8.8",
        ] {
            assert!(!endereco_local(&ip.parse().unwrap()), "{ip}");
        }
    }
}
