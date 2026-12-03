fn main() {
    for _ in 0..3 {
        let t = std::time::Instant::now();
        let ports = telarterm_sys::all_listening_ports();
        let infos: Vec<_> = ports
            .iter()
            .filter_map(|p| telarterm_sys::info(p.pid))
            .collect();
        println!(
            "{} ports, {} processes, {:?}",
            ports.len(),
            infos.len(),
            t.elapsed()
        );
    }
}
