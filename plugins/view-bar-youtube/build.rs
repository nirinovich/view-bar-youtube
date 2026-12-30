// O manifesto libera janelas filhas transparentes (o mouse do fundo 3D) e a escala certa em cada monitor.
// embed_resource funciona nos dois toolchains: o /MANIFEST:EMBED do link.exe nao existe no GNU.
fn main() {
    embed_resource::compile("app.rc", embed_resource::NONE).manifest_required().unwrap();
}