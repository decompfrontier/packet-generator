#![allow(clippy::expect_used, reason = "Sir, this is a test file")]

use std::{
    env::current_dir,
    fs::File,
    io::Write,
    path::{Path, PathBuf},
    process::Stdio,
};

use packet_generator::{
    generators::{
        Generator,
        cpp::{self, CxxGenerator, FileMode},
        write_sources,
    },
    intermediate::DefinitionRegistry,
    kdl_parser::{Diagnostics, Parser},
};

use stringcase::Caser;
use vfs::{DiskFS, DiskFSRoot, Vfs};

const PROJECT_DIR: &str = env!("CARGO_MANIFEST_DIR");

fn setup_e2e_registry(main_file: PathBuf) -> (DefinitionRegistry, Diagnostics) {
    let parser = {
        let cwd = current_dir().expect("Can read CWD");
        let root = DiskFSRoot::new("default", &cwd).expect("The root is wellformed");
        let vfs = DiskFS::new([root]).expect("can build vfs");
        Parser::new(vfs)
    };
    let path = parser
        .vfs()
        .normalize_path(main_file)
        .expect("We control the test");

    packet_generator::parse_kdl([path.as_path_ref()], &parser)
        .map_err(|error| {
            error.diagnostics.print();
            miette::Report::new(error)
        })
        .expect("we control the files")
}

fn create_file(path: impl AsRef<Path>, content: &str) {
    let mut f = File::create(path).expect("FS must create files");
    f.write_all(content.as_bytes())
        .expect("FS must write bytes");
}

fn generic_e2e_cxx_glaze_harness(path_entrypoint: PathBuf, test_name: &str, file_mode: FileMode) {
    let glaze_version = std::env::var("GLAZE_VERSION").unwrap_or_else(|_| String::from("v9.1.0"));

    let (defs, _) = setup_e2e_registry(path_entrypoint);

    let generation_basepath =
        PathBuf::from_iter([PROJECT_DIR, "target", &format!("test-e2e-{test_name}")]);

    let _file = std::fs::create_dir_all(&generation_basepath);

    let generator = CxxGenerator::new(
        cpp::JSONLibrary::Glaze,
        Some(cpp::TestingLibrary::GoogleTest),
    )
    .with_file_mode(file_mode);

    let sources = generator
        .generate(&defs, "main")
        .expect("should generate good code");

    write_sources(&generation_basepath, &sources).expect("should be able to generate sources");

    let test_sources = sources
        .iter()
        .filter(|source| source.filename.extension().is_some_and(|ext| ext == "cpp"))
        .map(|source| source.filename.to_string_lossy().replace('\\', "/"))
        .collect::<Vec<_>>()
        .join("\n    ");

    let header_includes = sources
        .iter()
        .filter(|source| source.filename.extension().is_some_and(|ext| ext == "hpp"))
        .map(|source| {
            format!(
                "#include \"{}\"",
                source.filename.to_string_lossy().replace('\\', "/")
            )
        })
        .collect::<Vec<_>>()
        .join("\n");

    {
        // this should be enough as cmake should be clever
        let runtime_dir = PROJECT_DIR.replace('\\', "/") + "/assets/runtime/cpp";
        println!("Runtime dir: {runtime_dir}");
        let test_name = test_name.to_snake_case();
        let cmake_file_content = format!(
            r#"
cmake_minimum_required(VERSION 3.31)
project(kdl_generator_e2e_{test_name}_test_suite)
set(CMAKE_CXX_STANDARD 23)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)

include(FetchContent)

FetchContent_Declare(
  glaze
  GIT_REPOSITORY https://github.com/stephenberry/glaze.git
  GIT_TAG {glaze_version}
  GIT_SHALLOW TRUE
)

FetchContent_MakeAvailable(glaze)

FetchContent_Declare(
  googletest
  GIT_REPOSITORY https://github.com/google/googletest/
  GIT_TAG main
  GIT_SHALLOW TRUE
)
FetchContent_MakeAvailable(googletest)

include(GoogleTest)

if (MSVC)
    set(CMAKE_CXX_FLAGS "${{CMAKE_CXX_FLAGS}} /Zc:__cplusplus /MP /utf-8 /W3 /permissive-")
else()
    set(CMAKE_CXX_FLAGS "${{CMAKE_CXX_FLAGS}} -Wall -fno-permissive")
endif()

add_subdirectory("${{CMAKE_CURRENT_SOURCE_DIR}}/../../assets/runtime/cpp" "${{CMAKE_CURRENT_BINARY_DIR}}/pkgen")

add_executable(${{PROJECT_NAME}}
    main.cpp
    {test_sources}
)
target_link_libraries(${{PROJECT_NAME}} PRIVATE glaze::glaze pkgen_cpp GTest::gtest_main)
target_compile_features(${{PROJECT_NAME}} PUBLIC cxx_std_23)
gtest_discover_tests(${{PROJECT_NAME}})
enable_testing()
    "#
        );

        create_file(
            generation_basepath.join("CMakeLists.txt"),
            &cmake_file_content,
        );
    }

    {
        let main_cpp_content = format!(
            r#"{header_includes}

// Intentionally empty, let the compiler check the headers.
"#
        );

        create_file(generation_basepath.join("main.cpp"), &main_cpp_content);
    }

    {
        let cmake_args = &["-S", ".", "-B", "build/"];
        let cmake_output = std::process::Command::new("cmake")
            .current_dir(&generation_basepath)
            .args(cmake_args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .expect("the OS can spawn CMake process");

        let stdout = str::from_utf8(&cmake_output.stdout).expect("CMake output is UTF-8");
        let stderr = str::from_utf8(&cmake_output.stderr).expect("CMake error output is UTF-8");

        println!("CMake stdout:\n{stdout}");
        println!("CMake stderr:\n{stderr}");

        assert!(cmake_output.status.success());
    }

    {
        let cmake_args = &["--build", "build"];
        let cmake_output = std::process::Command::new("cmake")
            .current_dir(&generation_basepath)
            .args(cmake_args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .expect("the OS can spawn CMake process");

        let stdout = str::from_utf8(&cmake_output.stdout).expect("CMake output is UTF-8");
        let stderr = str::from_utf8(&cmake_output.stderr).expect("CMake error output is UTF-8");

        println!("CMake stdout:\n{stdout}");
        println!("CMake stderr:\n{stderr}");

        assert!(cmake_output.status.success());
    }

    {
        let ctest_args = &["--test-dir", "build", "--output-on-failure"];
        let ctest_output = std::process::Command::new("ctest")
            .current_dir(&generation_basepath)
            .args(ctest_args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .expect("the OS can spawn CMake process");

        let stdout = str::from_utf8(&ctest_output.stdout).expect("CTest output is UTF-8");
        let stderr = str::from_utf8(&ctest_output.stderr).expect("CTest error output is UTF-8");

        println!("CTest stdout:\n{stdout}");
        println!("CTest stderr:\n{stderr}");

        assert!(ctest_output.status.success());
    }
}

#[test]
fn e2e_can_compile_cxx_glaze_stresstest() {
    generic_e2e_cxx_glaze_harness(
        PathBuf::from_iter(["tests", "defs", "main.kdl"]),
        "generic-definitions",
        FileMode::MultipleHeaders,
    );
}

#[test]
fn e2e_can_compile_cxx_glaze_single_header() {
    generic_e2e_cxx_glaze_harness(
        PathBuf::from_iter(["tests", "defs", "main.kdl"]),
        "generic-definitions-single-header",
        FileMode::SingleHeader,
    );
}

#[test]
fn e2e_can_compile_cxx_glaze_brave_frontier() {
    generic_e2e_cxx_glaze_harness(
        PathBuf::from_iter(["assets", "all.kdl"]),
        "brave-frontier",
        FileMode::MultipleHeaders,
    );
}

#[test]
fn e2e_can_compile_cxx_glaze_brave_frontier_single_header() {
    generic_e2e_cxx_glaze_harness(
        PathBuf::from_iter(["assets", "all.kdl"]),
        "brave-frontier-single-header",
        FileMode::SingleHeader,
    );
}
