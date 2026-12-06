//! On Windows targets, embed the icon (`assets/orcbook.ico`, drawn by
//! `tools/make_icon.py`) and the version information shown in the file's
//! Properties. Elsewhere nothing to do.

fn main() {
    println!("cargo:rerun-if-changed=../../assets/orcbook.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon_with_id("../../assets/orcbook.ico", "1")
        .set("ProductName", "orcbook")
        .set("FileDescription", "orcbook: plays Warcraft Adventures: Lord of the Clans from its original data files")
        .set("CompanyName", "Silureth")
        .set("LegalCopyright", "Copyright (c) 2026 Silureth. MIT or Apache-2.0.");
    res.compile().expect("embedding the Windows icon and version information");
}
