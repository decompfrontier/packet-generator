#![allow(
    clippy::unwrap_used,
    clippy::panic_in_result_fn,
    clippy::expect_used,
    reason = "Sir, this is a benchmark"
)]

use criterion::{Criterion, criterion_group, criterion_main};
use packet_generator::{
    intermediate::DefinitionRegistry,
    kdl_parser::{Diagnostics, ParseError, Parser},
};

use vfs::{InMemoryFS, Vfs, VfsPathBuf};

fn parse_files(
    path: &VfsPathBuf<InMemoryFS>,
    parser: &Parser<InMemoryFS>,
) -> Result<(DefinitionRegistry, Diagnostics), ParseError> {
    let res = packet_generator::parse_kdl([path.as_path_ref()], parser);

    assert!(
        res.is_ok(),
        "parser failed with reason: {}",
        res.unwrap_err()
    );

    res
}

fn add_all_paths(prefix: &str, directory: &str, fs: &mut InMemoryFS) {
    let mst_paths =
        glob::glob(&format!("{prefix}/{directory}/**/*.kdl")).expect("pattern is correct");

    for path in mst_paths {
        let path = path.expect("FS works");
        let content = std::fs::read_to_string(&path).expect("FS works");

        let vfs_path = path.strip_prefix(prefix).expect("can remove assets prefix");
        let vfs_path = fs.normalize_path(vfs_path).expect("we control files");

        // SAFETY: It's a benchmark.
        let _file = fs.add_file(&vfs_path.as_path_ref(), &content);
    }
}

fn build_stresstest_input() -> (VfsPathBuf<InMemoryFS>, Parser<InMemoryFS>) {
    let mut fs = InMemoryFS::new();

    add_all_paths("tests/defs", "", &mut fs);

    let parser = Parser::new(fs);
    let path = parser
        .vfs()
        .normalize_path("main.kdl")
        .expect("we control files");

    (path, parser)
}

fn build_gamefrontier_input() -> (VfsPathBuf<InMemoryFS>, Parser<InMemoryFS>) {
    let mut fs = InMemoryFS::new();

    add_all_paths("assets", "mst", &mut fs);
    add_all_paths("assets", "net", &mut fs);

    let vfs_path = fs.normalize_path("all.kdl").expect("we control files");

    // SAFETY: It's a benchmark.
    let _file = fs.add_file(&vfs_path.as_path_ref(), include_str!("../assets/all.kdl"));

    let parser = Parser::new(fs);
    let path = parser
        .vfs()
        .normalize_path("all.kdl")
        .expect("we control files");

    (path, parser)
}

fn criterion_benchmark(c: &mut Criterion) {
    let mut group = c.benchmark_group("parsing");

    {
        let (path, parser) = build_stresstest_input();
        group.bench_with_input(
            criterion::BenchmarkId::from_parameter("stress-test files"),
            &(path, parser),
            |b, (path, parser)| {
                b.iter_with_large_drop(|| parse_files(path, parser));
            },
        );
    }

    {
        let (path, parser) = build_gamefrontier_input();
        group.bench_with_input(
            criterion::BenchmarkId::from_parameter("Brave Frontier files"),
            &(path, parser),
            |b, (path, parser)| {
                b.iter_with_large_drop(|| parse_files(path, parser));
            },
        );
    }

    group.finish();
}

criterion_group!(benches, criterion_benchmark);
criterion_main!(benches);
