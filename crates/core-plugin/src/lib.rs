#![forbid(unsafe_code)]

//! Capability-scoped single-file plugin sandbox host contract.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum PluginError {
    #[error("capability denied: {0}")]
    CapabilityDenied(String),
    #[error("module refused: {0}")]
    Module(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PluginCapability {
    ReadMetadata,
    CustomColumn,
    PreviewRenderer,
}

fn refused(e: impl std::fmt::Display) -> PluginError {
    PluginError::Module(e.to_string())
}

/// Preview ABI: size in bytes -> numeric annotation. No WASI, host imports or filenames.
pub fn annotation(
    bytes: &[u8],
    size: i64,
    access: &[PluginCapability],
) -> Result<i64, PluginError> {
    use wasmi::{Config, Engine, Linker, Module, Store, StoreLimitsBuilder};
    for cap in [
        PluginCapability::ReadMetadata,
        PluginCapability::PreviewRenderer,
    ] {
        if !access.contains(&cap) {
            return Err(PluginError::CapabilityDenied(format!("{cap:?}")));
        }
    }
    if bytes.len() > 65536 {
        return Err(refused("module exceeds 64 KiB"));
    }
    let mut config = Config::default();
    config.consume_fuel(true);
    let engine = Engine::new(&config);
    let module = Module::new(&engine, bytes).map_err(refused)?;
    if module.imports().next().is_some() {
        return Err(refused("imports disabled"));
    }
    let limits = StoreLimitsBuilder::new()
        .memory_size(262144)
        .instances(1)
        .memories(1)
        .tables(1)
        .table_elements(128)
        .build();
    let mut store = Store::new(&engine, limits);
    store.limiter(|s| s);
    store.set_fuel(50000).map_err(refused)?;
    let instance = Linker::new(&engine)
        .instantiate(&mut store, &module)
        .map_err(refused)?
        .start(&mut store)
        .map_err(refused)?;
    instance
        .get_typed_func::<i64, i64>(&store, "preview")
        .map_err(refused)?
        .call(&mut store, size)
        .map_err(refused)
}

#[test]
fn grant_and_resource_limits() -> Result<(), Box<dyn std::error::Error>> {
    let grants = [
        PluginCapability::ReadMetadata,
        PluginCapability::PreviewRenderer,
    ];
    let good = wat::parse_str(
        r#"(module (func (export "preview") (param i64)(result i64) local.get 0 i64.const 2 i64.mul))"#,
    )?;
    assert_eq!(annotation(&good, 20, &grants)?, 40);
    assert!(annotation(&good, 20, &grants[..1]).is_err());
    for body in [
        r#"(import "os" "file" (func))"#,
        "(memory 8)",
        "(func $run (loop br 0)) (start $run)",
    ] {
        let module = wat::parse_str(format!(
            r#"(module {body} (func (export "preview") (param i64)(result i64) local.get 0))"#
        ))?;
        assert!(annotation(&module, 20, &grants).is_err())
    }
    Ok(())
}
