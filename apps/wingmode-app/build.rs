#[path = "../../packaging/windows/resources.rs"]
mod resources;

fn main() {
    resources::embed("wingmode-app.exe.manifest", "Wingmode");
}
