use smithay::reexports::wayland_server::Display;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let _display = Display::<()>::new()?;
    println!("PickleDE foundation");
    Ok(())
}
