fn main() -> std::io::Result<()> {
    use std::io::Write;
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        writeln!(std::io::stdout(), "cargo:rustc-link-lib=advapi32")?;
    }
    Ok(())
}
