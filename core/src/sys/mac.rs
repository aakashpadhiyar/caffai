//! macOS: IOKit power assertions, libproc, PRIO_DARWIN_BG, DisplayServices brightness.
use super::{Hold, Proc};
use crate::util::{home, Res, LID_LABEL};
use std::ffi::{c_void, CString};
use std::os::raw::c_char;
use std::sync::OnceLock;

// MARK: CoreFoundation, just what's needed

type CFRef = *const c_void;
const UTF8: u32 = 0x0800_0100;

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFStringCreateWithCString(a: CFRef, s: *const c_char, enc: u32) -> CFRef;
    fn CFStringGetCString(s: CFRef, buf: *mut c_char, len: isize, enc: u32) -> u8;
    fn CFRelease(x: CFRef);
    fn CFGetTypeID(x: CFRef) -> usize;
    fn CFStringGetTypeID() -> usize;
    fn CFNumberGetTypeID() -> usize;
    fn CFBooleanGetTypeID() -> usize;
    fn CFNumberGetValue(n: CFRef, t: isize, out: *mut c_void) -> u8;
    fn CFBooleanGetValue(b: CFRef) -> u8;
    fn CFDictionaryGetValue(d: CFRef, k: CFRef) -> CFRef;
    fn CFDictionaryGetCount(d: CFRef) -> isize;
    fn CFDictionaryGetKeysAndValues(d: CFRef, keys: *mut CFRef, vals: *mut CFRef);
    fn CFArrayGetCount(a: CFRef) -> isize;
    fn CFArrayGetValueAtIndex(a: CFRef, i: isize) -> CFRef;
}

/// An owned CF object, released on drop.
struct Owned(CFRef);
impl Drop for Owned {
    fn drop(&mut self) { if !self.0.is_null() { unsafe { CFRelease(self.0) } } }
}

fn cfstr(s: &str) -> Owned {
    let c = CString::new(s).unwrap_or_default();
    Owned(unsafe { CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), UTF8) })
}

fn cf_string(v: CFRef) -> Option<String> {
    if v.is_null() || unsafe { CFGetTypeID(v) != CFStringGetTypeID() } { return None }
    let mut buf = vec![0 as c_char; 1024];
    (unsafe { CFStringGetCString(v, buf.as_mut_ptr(), buf.len() as isize, UTF8) } != 0)
        .then(|| unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) }.to_string_lossy().into_owned())
}

fn cf_i64(v: CFRef) -> Option<i64> {
    if v.is_null() || unsafe { CFGetTypeID(v) != CFNumberGetTypeID() } { return None }
    let mut n: i64 = 0;
    (unsafe { CFNumberGetValue(v, 4 /* kCFNumberSInt64Type */, &mut n as *mut i64 as *mut c_void) } != 0).then_some(n)
}

fn cf_bool(v: CFRef) -> Option<bool> {
    if v.is_null() || unsafe { CFGetTypeID(v) != CFBooleanGetTypeID() } { return None }
    Some(unsafe { CFBooleanGetValue(v) } != 0)
}

fn get(d: CFRef, key: &str) -> CFRef {
    let k = cfstr(key);
    unsafe { CFDictionaryGetValue(d, k.0) }
}

fn array(a: CFRef) -> Vec<CFRef> {
    (0..unsafe { CFArrayGetCount(a) }).map(|i| unsafe { CFArrayGetValueAtIndex(a, i) }).collect()
}

// MARK: IOKit

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOPMAssertionCreateWithDescription(t: CFRef, name: CFRef, details: CFRef, reason: CFRef, loc: CFRef, timeout: f64, action: CFRef, id: *mut u32) -> i32;
    fn IOPMAssertionRelease(id: u32) -> i32;
    fn IOPMCopyAssertionsByProcess(out: *mut CFRef) -> i32;
    fn IOPSCopyPowerSourcesInfo() -> CFRef;
    fn IOPSCopyPowerSourcesList(blob: CFRef) -> CFRef;
    fn IOPSGetPowerSourceDescription(blob: CFRef, ps: CFRef) -> CFRef;
    fn IOServiceMatching(name: *const c_char) -> CFRef;
    fn IOServiceGetMatchingService(port: u32, matching: CFRef) -> u32;
    fn IORegistryEntryCreateCFProperty(e: u32, key: CFRef, alloc: CFRef, opts: u32) -> CFRef;
    fn IOObjectRelease(o: u32) -> i32;
}

/// A named power assertion; macOS drops it by itself if this process dies.
pub struct Awake(u32);
impl Awake {
    pub fn new(h: Hold, reason: &str) -> Res<Awake> {
        let (t, name) = match h {
            Hold::System => ("PreventUserIdleSystemSleep", "caffai"),
            Hold::Display => ("PreventUserIdleDisplaySleep", "caffai display"),
            Hold::Lid => ("PreventUserIdleSystemSleep", "caffai lid"),
        };
        let (t, name, reason) = (cfstr(t), cfstr(name), cfstr(reason));
        let mut id = 0u32;
        let r = unsafe { IOPMAssertionCreateWithDescription(t.0, name.0, std::ptr::null(), reason.0, std::ptr::null(), 0.0, std::ptr::null(), &mut id) };
        if r == 0 { Ok(Awake(id)) } else { Err("macOS refused the power assertion".into()) }
    }
}
impl Drop for Awake {
    fn drop(&mut self) { unsafe { IOPMAssertionRelease(self.0) }; }
}

pub struct Held { pub pid: i32, pub proc_name: String, pub kind: String, pub name: String, pub on_behalf: Option<i32> }

pub fn held() -> Vec<Held> {
    let mut d: CFRef = std::ptr::null();
    if unsafe { IOPMCopyAssertionsByProcess(&mut d) } != 0 || d.is_null() { return vec![] }
    let d = Owned(d);
    let n = unsafe { CFDictionaryGetCount(d.0) } as usize;
    let (mut keys, mut vals) = (vec![std::ptr::null(); n], vec![std::ptr::null(); n]);
    unsafe { CFDictionaryGetKeysAndValues(d.0, keys.as_mut_ptr(), vals.as_mut_ptr()) };
    let mut out = vec![];
    for (k, v) in keys.into_iter().zip(vals) {
        let Some(pid) = cf_i64(k) else { continue };
        for a in array(v) {
            out.push(Held {
                pid: pid as i32,
                proc_name: proc_name(pid as i32),
                kind: cf_string(get(a, "AssertType")).unwrap_or_else(|| "?".into()),
                name: cf_string(get(a, "AssertName")).unwrap_or_default(),
                on_behalf: cf_i64(get(a, "AssertionOnBehalfOfPID")).map(|p| p as i32),
            });
        }
    }
    out
}

/// What is keeping the Mac awake, in words. powerd's own "while display is on" line is noise.
pub fn why_lines() -> Vec<String> {
    const KINDS: [&str; 5] = ["PreventUserIdleSystemSleep", "PreventSystemSleep", "PreventUserIdleDisplaySleep", "NoIdleSleepAssertion", "NoDisplaySleepAssertion"];
    let mut h: Vec<Held> = held().into_iter()
        .filter(|h| !(h.proc_name == "powerd" && h.name.starts_with("Powerd - Prevent sleep while display is on")) && KINDS.contains(&h.kind.as_str()))
        .collect();
    h.sort_by(|a, b| a.proc_name.cmp(&b.proc_name));
    h.iter().map(|h| {
        let what = if h.kind.contains("Display") { "the display" } else { "the system" };
        format!("{} holds {what} awake{}", h.proc_name, if h.name.is_empty() { String::new() } else { format!(" · \"{}\"", h.name) })
    }).collect()
}

/// Apps playing or capturing audio or video, by assertion name. They are slowed but never frozen.
pub fn media_pids() -> Vec<i32> {
    // ponytail: matches assertion names, not real audio/camera state; refine if it misses an app
    held().into_iter().filter(|h| {
        let n = h.name.to_lowercase();
        ["audio", "camera", "microphone", "capture"].iter().any(|w| n.contains(w))
    }).map(|h| h.on_behalf.unwrap_or(h.pid)).collect()
}

/// (percent, on AC power) of the internal battery; None on a desktop.
pub fn battery() -> Option<(i64, bool)> {
    let info = Owned(unsafe { IOPSCopyPowerSourcesInfo() });
    if info.0.is_null() { return None }
    let list = Owned(unsafe { IOPSCopyPowerSourcesList(info.0) });
    if list.0.is_null() { return None }
    for ps in array(list.0) {
        let d = unsafe { IOPSGetPowerSourceDescription(info.0, ps) };
        if d.is_null() || cf_string(get(d, "Type")).as_deref() != Some("InternalBattery") { continue }
        let cur = cf_i64(get(d, "Current Capacity"))?;
        let max = cf_i64(get(d, "Max Capacity")).unwrap_or(100);
        let ac = cf_string(get(d, "Power Source State")).as_deref() == Some("AC Power");
        return Some((if max > 0 { cur * 100 / max } else { cur }, ac));
    }
    None
}

extern "C" {
    fn notify_register_check(name: *const c_char, token: *mut i32) -> u32;
    fn notify_get_state(token: i32, state: *mut u64) -> u32;
}

/// 0 nominal, 1 fair, 2 serious, 3 critical: the system thermal pressure level.
pub fn thermal() -> u8 {
    static TOKEN: OnceLock<Option<i32>> = OnceLock::new();
    let token = TOKEN.get_or_init(|| {
        let name = CString::new("com.apple.system.thermalpressurelevel").unwrap();
        let mut t = 0;
        (unsafe { notify_register_check(name.as_ptr(), &mut t) } == 0).then_some(t)
    });
    let mut level = 0u64;
    match token { Some(t) if unsafe { notify_get_state(*t, &mut level) } == 0 => level.min(3) as u8, _ => 0 }
}

/// A boolean property of IOPMrootDomain, such as AppleClamshellState.
pub fn root_bool(key: &str) -> bool {
    let name = CString::new("IOPMrootDomain").unwrap();
    let svc = unsafe { IOServiceGetMatchingService(0, IOServiceMatching(name.as_ptr())) };
    if svc == 0 { return false }
    let k = cfstr(key);
    let v = Owned(unsafe { IORegistryEntryCreateCFProperty(svc, k.0, std::ptr::null(), 0) });
    unsafe { IOObjectRelease(svc) };
    cf_bool(v.0).unwrap_or(false)
}

pub fn clamshell_closed() -> bool { root_bool("AppleClamshellState") }

// MARK: brightness of the built-in display

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGGetOnlineDisplayList(max: u32, ids: *mut u32, n: *mut u32) -> i32;
    fn CGDisplayIsBuiltin(id: u32) -> u32;
}

type GetB = unsafe extern "C" fn(u32, *mut f32) -> i32;
type SetB = unsafe extern "C" fn(u32, f32) -> i32;

// ponytail: DisplayServices is private but is what the brightness keys use; Apple Silicon has no public API for this.
fn display_services() -> Option<(GetB, SetB)> {
    static F: OnceLock<Option<(GetB, SetB)>> = OnceLock::new();
    *F.get_or_init(|| unsafe {
        let path = CString::new("/System/Library/PrivateFrameworks/DisplayServices.framework/DisplayServices").unwrap();
        let h = libc::dlopen(path.as_ptr(), libc::RTLD_NOW);
        if h.is_null() { return None }
        let (g, s) = (CString::new("DisplayServicesGetBrightness").unwrap(), CString::new("DisplayServicesSetBrightness").unwrap());
        let (g, s) = (libc::dlsym(h, g.as_ptr()), libc::dlsym(h, s.as_ptr()));
        (!g.is_null() && !s.is_null()).then(|| (std::mem::transmute::<*mut c_void, GetB>(g), std::mem::transmute::<*mut c_void, SetB>(s)))
    })
}

fn builtin_display() -> Option<u32> {
    let (mut ids, mut n) = ([0u32; 16], 0u32);
    unsafe { CGGetOnlineDisplayList(16, ids.as_mut_ptr(), &mut n) };
    ids[..n as usize].iter().copied().find(|id| unsafe { CGDisplayIsBuiltin(*id) } != 0)
}

pub fn brightness() -> Option<f32> {
    let ((get, _), id) = (display_services()?, builtin_display()?);
    let mut b = 0f32;
    (unsafe { get(id, &mut b) } == 0).then_some(b)
}

pub fn set_brightness(b: f32) -> bool {
    match (display_services(), builtin_display()) { (Some((_, set)), Some(id)) => unsafe { set(id, b) == 0 }, _ => false }
}

/// The root helper that applies `pmset disablesleep` is installed (not necessarily running).
pub fn lid_ready() -> bool { std::path::Path::new(&format!("/Library/LaunchDaemons/{LID_LABEL}.plist")).exists() }

// MARK: processes

/// Only apps in these folders are ever touched. System services are left alone by construction.
/// CAFFAI_APP_ROOTS (colon-separated) narrows this for tests.
pub fn app_roots() -> Vec<String> {
    match std::env::var("CAFFAI_APP_ROOTS") {
        Ok(r) => r.split(':').filter(|s| !s.is_empty()).map(str::to_string).collect(),
        Err(_) => vec!["/Applications/".into(), "/System/Applications/".into(), format!("{}/Applications/", home().display())],
    }
}

/// Outermost .app bundle name for an executable in the app folders.
fn app_of(path: &str, roots: &[String]) -> Option<String> {
    if !roots.iter().any(|r| path.starts_with(r.as_str())) { return None }
    let end = path.find(".app/")?;
    Some(path[..end].rsplit('/').next()?.to_string())
}

pub fn proc_path(pid: i32) -> String {
    let mut buf = vec![0u8; 4096];
    let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr() as *mut c_void, buf.len() as u32) };
    if n > 0 { String::from_utf8_lossy(&buf[..n as usize]).into_owned() } else { String::new() }
}

pub fn proc_name(pid: i32) -> String {
    let p = proc_path(pid);
    if p.is_empty() { format!("pid {pid}") } else { p.rsplit('/').next().unwrap_or(&p).to_string() }
}

fn bsd_info(pid: i32) -> Option<libc::proc_bsdinfo> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    (unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, &mut info as *mut _ as *mut c_void, size) } == size).then_some(info)
}

pub fn proc_start(pid: i32) -> Option<i64> { bsd_info(pid).map(|i| i.pbi_start_tvsec as i64) }

fn all_pids() -> Vec<i32> {
    let n = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    if n <= 0 { return vec![] }
    let mut pids = vec![0i32; n as usize + 64];
    let got = unsafe { libc::proc_listallpids(pids.as_mut_ptr() as *mut c_void, (pids.len() * 4) as i32) };
    pids.truncate(got.max(0) as usize);
    pids.retain(|p| *p > 0);
    pids
}

/// Is any process, root's included, running a program of this name? Every status asks, so it starts no `pgrep`.
pub fn running(name: &str) -> bool { all_pids().into_iter().any(|p| proc_path(p).rsplit('/').next() == Some(name)) }

/// Every process owned by the current user.
pub fn list_procs() -> Vec<Proc> {
    let (uid, roots) = (unsafe { libc::getuid() }, app_roots());
    all_pids().into_iter().filter_map(|pid| {
        let info = bsd_info(pid).filter(|i| i.pbi_uid == uid)?;
        let path = proc_path(pid);
        Some(Proc { pid, ppid: info.pbi_ppid as i32, start: info.pbi_start_tvsec as i64, app: app_of(&path, &roots), path, unit: None })
    }).collect()
}

/// Total CPU time used by a process so far, in nanoseconds.
#[allow(deprecated)] // libc's mach_timebase_info: still the system call, just "moved" to another crate
pub fn cpu_nanos(pid: i32) -> Option<u64> {
    static TB: OnceLock<(u64, u64)> = OnceLock::new();
    let (num, den) = *TB.get_or_init(|| {
        let mut t = libc::mach_timebase_info { numer: 0, denom: 0 };
        unsafe { libc::mach_timebase_info(&mut t) };
        (t.numer as u64, (t.denom as u64).max(1))
    });
    let mut ti: libc::proc_taskinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_taskinfo>() as i32;
    (unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTASKINFO, 0, &mut ti as *mut _ as *mut c_void, size) } == size)
        .then(|| (ti.pti_total_user + ti.pti_total_system) * num / den)
}

const PRIO_DARWIN_PROCESS: i32 = 4;
const PRIO_DARWIN_BG: i32 = 0x1000;

/// Background band (low CPU priority, throttled disk I/O) on or off for one process.
pub fn slow(p: &Proc, on: bool) -> bool { slow_pid(p.pid, None, on) }
pub fn slow_pid(pid: i32, _unit: Option<&str>, on: bool) -> bool {
    unsafe { libc::setpriority(PRIO_DARWIN_PROCESS, pid as libc::id_t, if on { PRIO_DARWIN_BG } else { 0 }) == 0 }
}

/// Name of the frontmost app, from LaunchServices (no AppKit needed, and it updates even while the app is stopped).
pub fn front_app() -> Option<String> {
    let run = |args: &[&str]| std::process::Command::new("/usr/bin/lsappinfo").args(args).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).into_owned());
    let asn = run(&["front"])?.trim().to_string();
    if asn.is_empty() { return None }
    let info = run(&["info", "-only", "bundlepath", &asn])?;
    let path = info.split("path=\"").nth(1)?.split('"').next()?;
    Some(path.trim_end_matches('/').rsplit('/').next()?.trim_end_matches(".app").to_string())
}

// MARK: battery temperature (HID sensor, the same one BitMeter reads)

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOHIDEventSystemClientCreate(alloc: CFRef) -> CFRef;
    fn IOHIDEventSystemClientCopyServices(c: CFRef) -> CFRef;
    fn IOHIDServiceClientCopyProperty(s: CFRef, key: CFRef) -> CFRef;
    fn IOHIDServiceClientCopyEvent(s: CFRef, kind: i64, options: i32, time: i64) -> CFRef;
    fn IOHIDEventGetFloatValue(e: CFRef, field: i32) -> f64;
}

/// Battery temperature in °C. macOS 27 on Apple silicon has no `Temperature` key on AppleSmartBattery,
/// so this reads the "gas gauge battery" HID sensor. None on a Mac without a battery.
pub fn battery_temp() -> Option<f64> {
    // ponytail: the service list is built once and kept for the life of the process (listing costs ~50 ms)
    static SVC: OnceLock<Option<usize>> = OnceLock::new();
    let svc = (*SVC.get_or_init(|| unsafe {
        let client = IOHIDEventSystemClientCreate(std::ptr::null());
        if client.is_null() { return None }
        let list = IOHIDEventSystemClientCopyServices(client);
        if list.is_null() { return None }
        let key = cfstr("Product");
        array(list).into_iter().find(|s| {
            let v = Owned(IOHIDServiceClientCopyProperty(*s, key.0));
            cf_string(v.0).is_some_and(|n| n == "gas gauge battery")
        }).map(|s| s as usize)
    }))? as CFRef;
    const TEMPERATURE: i64 = 15; // kIOHIDEventTypeTemperature
    let ev = Owned(unsafe { IOHIDServiceClientCopyEvent(svc, TEMPERATURE, 0, 0) });
    if ev.0.is_null() { return None }
    let t = unsafe { IOHIDEventGetFloatValue(ev.0, (TEMPERATURE as i32) << 16) };
    (t > 0.0 && t < 150.0).then_some(t)
}

/// Whether `pmset disablesleep` is on right now (what the lid helper sets). None if pmset can't be read.
pub fn sleep_disabled() -> Option<bool> {
    let out = std::process::Command::new("/usr/bin/pmset").arg("-g").output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().find(|l| l.trim_start().starts_with("SleepDisabled"))?;
    Some(line.split_whitespace().last() == Some("1"))
}

pub fn notify_now(msg: &str) {
    let esc = msg.replace('\\', "\\\\").replace('"', "\\\"");
    let _ = std::process::Command::new("/usr/bin/osascript").args(["-e", &format!("display notification \"{esc}\" with title \"caffai\"")]).spawn().map(|mut c| { std::thread::spawn(move || { let _ = c.wait(); }); });
}

#[cfg(test)]
mod tests {
    #[test]
    fn running_finds_a_program_by_name() {
        assert!(super::running(&super::proc_name(std::process::id() as i32)));
        assert!(super::running("launchd"), "other users' processes are visible too");
        assert!(!super::running("no-such-program-caffai"));
    }
}
