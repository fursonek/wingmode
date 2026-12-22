#[path = "../../packaging/windows/resources.rs"]
mod resources;

fn main() {
    resources::embed("wingmode.exe.manifest", "Wingmode command line");
}
