use copy_to_output::copy_to_output;
use std::env;
use wesl::Wesl;

fn copy_assets() {
    println!("cargo:rerun-if-changed=assets/*");
    copy_to_output("assets", &env::var("PROFILE").unwrap()).expect("Could not copy assets");
}

fn compile_shaders() {
    let wesl = Wesl::new("src/shaders");
    wesl.build_artifact(
        &"package::passes::s00_gbuffer_sprite".parse().unwrap(),
        "gbuffer_sprite",
    );
    wesl.build_artifact(
        &"package::passes::s01_gbuffer_sensor".parse().unwrap(),
        "gbuffer_sensor",
    );
    wesl.build_artifact(
        &"package::passes::s02_gbuffer_door".parse().unwrap(),
        "gbuffer_door",
    );
    wesl.build_artifact(
        &"package::passes::s03_light_segment".parse().unwrap(),
        "light_segment",
    );
    wesl.build_artifact(
        &"package::passes::s04_light_draw".parse().unwrap(),
        "light_draw",
    );
    wesl.build_artifact(
        &"package::passes::s05_light_accum".parse().unwrap(),
        "light_accum",
    );
    wesl.build_artifact(
        &"package::passes::s06_light_accum_mip".parse().unwrap(),
        "light_accum_mip",
    );
    wesl.build_artifact(
        &"package::passes::s07_compositor".parse().unwrap(),
        "compositor",
    );
}

fn main() {
    copy_assets();
    compile_shaders();
}
