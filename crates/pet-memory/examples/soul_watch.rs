//! cargo run -p pet-memory --example soul_watch -- assets-builtin/souls/pikachu/soul.md
use pet_memory::soul::SoulStore;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("expected a soul.md path")?;
    let store = SoulStore::watch(path, None)?;
    let mut last = None;
    loop {
        let status = store.status();
        let current = (status.snapshot.soul_sha256.clone(), status.error);
        if last.as_ref() != Some(&current) {
            println!(
                "{} {} {:?}",
                status.snapshot.meta.display_name, current.0, current.1
            );
            last = Some(current);
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}
