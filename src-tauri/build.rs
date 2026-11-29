fn main() {
    #[cfg(target_os = "windows")]
    {
        const ADMIN_MANIFEST: &str = r#"
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <dependency>
    <dependentAssembly>
      <assemblyIdentity
        type="win32"
        name="Microsoft.Windows.Common-Controls"
        version="6.0.0.0"
        processorArchitecture="*"
        publicKeyToken="6595b64144ccf1df"
        language="*"
      />
    </dependentAssembly>
  </dependency>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="requireAdministrator" uiAccess="false" />
      </requestedPrivileges>
    </security>
  </trustInfo>
</assembly>
"#;
        // Apply UAC `requireAdministrator` to release builds (`celestial.exe`) while keeping
        // `cargo test` / debug test harnesses runnable from non-elevated shells (avoids OS error 740).
        if std::env::var("PROFILE").as_deref() == Ok("release") {
            let attrs = tauri_build::Attributes::new().windows_attributes(
                tauri_build::WindowsAttributes::new().app_manifest(ADMIN_MANIFEST),
            );
            if let Err(err) = tauri_build::try_build(attrs) {
                panic!("failed building Tauri resources with UAC manifest: {err}");
            }
            return;
        }
    }

    tauri_build::build();
}
