fn main() {
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/luma-rgb.ico");
        res.set("ProductName", "LumaRGB");
        res.set("FileDescription", "LumaRGB Hardware RGB Lighting Controller");
        res.set("CompanyName", "LumaRGB");
        res.set("OriginalFilename", "luma-rgb.exe");
        res.set("LegalCopyright", "MIT License");
        res.set_manifest(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity version="0.1.3.0" processorArchitecture="*" name="LumaRGB.Desktop" type="win32"/>
  <description>LumaRGB Hardware RGB Lighting Controller</description>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
</assembly>
"#,
        );
        if let Err(e) = res.compile() {
            println!("cargo:warning=winresource compile skipped: {e}");
        }
    }
}
