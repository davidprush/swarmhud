//! SwarmHUD read-only network interface readers (S5b) for transport's discovery: getifaddrs (flags, IPv4/IPv6),
//! macOS SystemConfiguration getters (SCNetworkInterfaceCopyAll / GetBSDName / GetInterfaceType /
//! GetLocalizedDisplayName, SCDynamicStoreCopyValue of `State:/Network/Interface/<bsd>/Link`), and the SIOCGIFMEDIA get
//! ioctl. Nothing here changes an interface or any configuration: no set ioctls, no SCPreferences, no networksetup.
//! This is the only SwarmHUD crate besides telemetry with FFI; every unsafe block is a read with a SAFETY note.
#![deny(unsafe_op_in_unsafe_fn)]
#![warn(missing_docs)]

use std::ffi::CStr;
use std::net::{Ipv4Addr, Ipv6Addr};

/// One interface as getifaddrs reports it (all its address entries merged).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RawIf {
    /// BSD name (en0, bridge0, ...).
    pub bsd: String,
    /// IFF_* flags.
    pub flags: u32,
    /// IPv4 addresses.
    pub ipv4: Vec<Ipv4Addr>,
    /// IPv6 addresses (link-local ones carry "%bsd").
    pub ipv6: Vec<String>,
}

/// What SystemConfiguration knows about an interface.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScInfo {
    /// BSD name.
    pub bsd: String,
    /// SCNetworkInterfaceGetInterfaceType (kSCNetworkInterfaceType*: "Ethernet", "IEEE80211", "Bridge", ...).
    pub sc_type: Option<String>,
    /// SCNetworkInterfaceGetLocalizedDisplayName ("Wi-Fi", "Thunderbolt Bridge", "USB 10/100/1000 LAN", ...).
    pub display: Option<String>,
    /// SCDynamicStore `State:/Network/Interface/<bsd>/Link` "Active", when published.
    pub active: Option<bool>,
}


/// getifaddrs: flags and IPv4/IPv6 addresses per interface, in kernel order.
pub fn ifaddrs() -> std::io::Result<Vec<RawIf>> {
    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills head with a list we free below; we only read it.
    if unsafe { libc::getifaddrs(&mut head) } != 0 { return Err(std::io::Error::last_os_error()); }
    let mut out: Vec<RawIf> = Vec::new();
    let mut p = head;
    while !p.is_null() {
        // SAFETY: p is a node of the list getifaddrs returned and it is still alive.
        let ifa = unsafe { &*p };
        p = ifa.ifa_next;
        if ifa.ifa_name.is_null() { continue; }
        // SAFETY: ifa_name is a NUL-terminated C string owned by the list.
        let name = unsafe { CStr::from_ptr(ifa.ifa_name) }.to_string_lossy().into_owned();
        let idx = match out.iter().position(|r| r.bsd == name) { Some(i) => i, None => { out.push(RawIf { bsd: name.clone(), ..RawIf::default() }); out.len() - 1 } };
        let e = &mut out[idx];
        e.flags = ifa.ifa_flags;
        if ifa.ifa_addr.is_null() { continue; }
        // SAFETY: ifa_addr points at a sockaddr whose family says which concrete type it is.
        let fam = i32::from(unsafe { (*ifa.ifa_addr).sa_family });
        if fam == libc::AF_INET {
            // SAFETY: AF_INET means a sockaddr_in.
            let sin = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_in) };
            e.ipv4.push(Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr)));
        } else if fam == libc::AF_INET6 {
            // SAFETY: AF_INET6 means a sockaddr_in6.
            let sin6 = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_in6) };
            let mut b = sin6.sin6_addr.s6_addr;
            let link_local = b[0] == 0xfe && (b[1] & 0xc0) == 0x80;
            if link_local {
                // KAME-style embedded scope (macOS): clear bytes 2..4 for display.
                b[2] = 0;
                b[3] = 0;
                e.ipv6.push(format!("{}%{}", Ipv6Addr::from(b), name));
            } else {
                e.ipv6.push(Ipv6Addr::from(b).to_string());
            }
        }
    }
    // SAFETY: head came from getifaddrs and is freed once.
    unsafe { libc::freeifaddrs(head) };
    Ok(out)
}

#[cfg(target_os = "macos")]
mod mac {
    use super::ScInfo;
    use core_foundation::array::{CFArray, CFArrayRef};
    use core_foundation::base::{kCFAllocatorDefault, CFAllocatorRef, CFType, CFTypeRef, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::string::{CFString, CFStringRef};
    use std::os::raw::c_void;

    type ScIfRef = *const c_void;
    type ScStoreRef = *const c_void;

    #[link(name = "SystemConfiguration", kind = "framework")]
    extern "C" {
        fn SCNetworkInterfaceCopyAll() -> CFArrayRef;
        fn SCNetworkInterfaceGetBSDName(i: ScIfRef) -> CFStringRef;
        fn SCNetworkInterfaceGetInterfaceType(i: ScIfRef) -> CFStringRef;
        fn SCNetworkInterfaceGetLocalizedDisplayName(i: ScIfRef) -> CFStringRef;
        fn SCDynamicStoreCreate(alloc: CFAllocatorRef, name: CFStringRef, callout: *const c_void, ctx: *mut c_void) -> ScStoreRef;
        fn SCDynamicStoreCopyValue(store: ScStoreRef, key: CFStringRef) -> CFTypeRef;
    }

    fn string(r: CFStringRef) -> Option<String> {
        // SAFETY: a Get-rule CFString owned by its parent object, retained by wrap_under_get_rule.
        (!r.is_null()).then(|| unsafe { CFString::wrap_under_get_rule(r) }.to_string())
    }

    fn link_active(store: ScStoreRef, bsd: &str) -> Option<bool> {
        let key = CFString::new(&format!("State:/Network/Interface/{bsd}/Link"));
        // SAFETY: read-only copy of a dynamic store value (Create rule), released by the wrapper.
        let v = unsafe { SCDynamicStoreCopyValue(store, key.as_concrete_TypeRef()) };
        if v.is_null() { return None; }
        // SAFETY: v is a non-null CF object we own.
        let v = unsafe { CFType::wrap_under_create_rule(v) };
        let d = v.downcast::<CFDictionary>()?;
        let k = CFString::from_static_string("Active");
        let a = d.find(k.as_CFTypeRef() as *const c_void)?;
        // SAFETY: a dictionary value (Get rule).
        let a = unsafe { CFType::wrap_under_get_rule(*a as CFTypeRef) };
        a.downcast::<CFBoolean>().map(bool::from)
    }

    pub fn sc_interfaces() -> Vec<ScInfo> {
        // SAFETY: Create-rule array of SCNetworkInterfaceRef, released by the wrapper.
        let arr = unsafe { SCNetworkInterfaceCopyAll() };
        if arr.is_null() { return Vec::new(); }
        // SAFETY: arr is a non-null CFArray we own.
        let arr: CFArray<CFType> = unsafe { CFArray::wrap_under_create_rule(arr) };
        let name = CFString::from_static_string("swarmhud-discover");
        // SAFETY: a read-only dynamic store session with no callback.
        let store = unsafe { SCDynamicStoreCreate(kCFAllocatorDefault, name.as_concrete_TypeRef(), std::ptr::null(), std::ptr::null_mut()) };
        // SAFETY: owned (Create rule) when non-null; released when dropped.
        let _store_owner = (!store.is_null()).then(|| unsafe { CFType::wrap_under_create_rule(store as CFTypeRef) });
        let mut out = Vec::new();
        for item in arr.iter() {
            let i = item.as_CFTypeRef() as ScIfRef;
            // SAFETY: i is an SCNetworkInterfaceRef from the array; the getters return Get-rule strings.
            let Some(bsd) = string(unsafe { SCNetworkInterfaceGetBSDName(i) }) else { continue };
            // SAFETY: as above.
            let sc_type = string(unsafe { SCNetworkInterfaceGetInterfaceType(i) });
            // SAFETY: as above.
            let display = string(unsafe { SCNetworkInterfaceGetLocalizedDisplayName(i) });
            let active = if store.is_null() { None } else { link_active(store, &bsd) };
            out.push(ScInfo { bsd, sc_type, display, active });
        }
        out
    }

    /// struct ifmediareq as macOS declares it (net/if.h, #pragma pack(4): 44 bytes on arm64). Only status is read back.
    #[repr(C, packed(4))]
    #[allow(dead_code)]
    struct IfMediaReq { name: [u8; 16], current: i32, mask: i32, status: i32, active: i32, count: i32, ulist: *mut i32 }
    /// SIOCGIFMEDIA = _IOWR('i', 56, struct ifmediareq): a get request.
    const SIOCGIFMEDIA: libc::c_ulong = 0xC000_0000 | ((std::mem::size_of::<IfMediaReq>() as libc::c_ulong & 0x1fff) << 16) | ((b'i' as libc::c_ulong) << 8) | 56;
    const _: () = assert!(SIOCGIFMEDIA == 0xC02C_6938, "SIOCGIFMEDIA must be _IOWR('i', 56, 44-byte ifmediareq)");
    const IFM_AVALID: i32 = 0x1;
    const IFM_ACTIVE: i32 = 0x2;

    pub fn media_active(bsd: &str) -> Option<bool> {
        if bsd.len() >= 16 { return None; }
        // SAFETY: an unbound datagram socket used only as the ioctl handle; closed below.
        let fd = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0) };
        if fd < 0 { return None; }
        let mut req = IfMediaReq { name: [0; 16], current: 0, mask: 0, status: 0, active: 0, count: 0, ulist: std::ptr::null_mut() };
        req.name[..bsd.len()].copy_from_slice(bsd.as_bytes());
        // SAFETY: SIOCGIFMEDIA only reads the interface's media status into req (count 0, no list).
        let rc = unsafe { libc::ioctl(fd, SIOCGIFMEDIA, &mut req as *mut IfMediaReq) };
        // SAFETY: fd is ours.
        unsafe { libc::close(fd) };
        let status = req.status;
        (rc == 0 && status & IFM_AVALID != 0).then_some(status & IFM_ACTIVE != 0)
    }
}

/// SystemConfiguration's network interfaces (empty off macOS).
pub fn sc_interfaces() -> Vec<ScInfo> {
    #[cfg(target_os = "macos")]
    { mac::sc_interfaces() }
    #[cfg(not(target_os = "macos"))]
    { Vec::new() }
}

/// SIOCGIFMEDIA link status (None off macOS or when the driver reports none).
pub fn media_active(bsd: &str) -> Option<bool> {
    #[cfg(target_os = "macos")]
    { mac::media_active(bsd) }
    #[cfg(not(target_os = "macos"))]
    { let _ = bsd; None }
}
