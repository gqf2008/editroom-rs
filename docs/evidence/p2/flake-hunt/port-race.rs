//! Mimics `run_provider_check_validates_configuration_and_probes_local_endpoints`
//! as it was on main: bind a loopback listener on :0, probe it, drop it,
//! then probe the same port again and count how often it is still reachable.
//! Meanwhile N "other test" threads do what the other tests in the binary do:
//! `TcpListener::bind("127.0.0.1:0")`, hold the port briefly, drop it.
//! Usage: port_race <iterations> [other-threads]
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

fn probe(addr: std::net::SocketAddr) -> Result<(), String> {
    match TcpStream::connect_timeout(&addr, Duration::from_millis(300)) {
        Ok(_) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let iterations: usize = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(2000);
    let others: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(4);
    let stop = Arc::new(AtomicBool::new(false));
    let other_binds = Arc::new(AtomicUsize::new(0));
    let handles: Vec<_> = (0..others)
        .map(|_| {
            let stop = Arc::clone(&stop);
            let other_binds = Arc::clone(&other_binds);
            std::thread::spawn(move || {
                let mut held = Vec::new();
                while !stop.load(Ordering::Relaxed) {
                    if let Ok(l) = TcpListener::bind("127.0.0.1:0") {
                        other_binds.fetch_add(1, Ordering::Relaxed);
                        held.push(l); // hold a few at once, like the mock servers
                        if held.len() > 3 {
                            held.remove(0);
                        }
                    }
                    std::thread::yield_now();
                }
            })
        })
        .collect();
    let mut reachable_after_drop = 0usize;
    let mut examples = Vec::new();
    for i in 0..iterations {
        let listener = TcpListener::bind("127.0.0.1:0").expect("listener");
        let addr = listener.local_addr().expect("addr");
        if probe(addr).is_err() {
            eprintln!("iteration {i}: own listener not reachable?!");
        }
        drop(listener);
        if probe(addr).is_ok() {
            reachable_after_drop += 1;
            if examples.len() < 10 {
                examples.push((i, addr.to_string()));
            }
        }
    }
    stop.store(true, Ordering::Relaxed);
    for h in handles {
        let _ = h.join();
    }
    println!(
        "iterations={iterations} other_threads={others} other_binds={} reachable_after_drop={reachable_after_drop} examples={examples:?}",
        other_binds.load(Ordering::Relaxed)
    );
}
