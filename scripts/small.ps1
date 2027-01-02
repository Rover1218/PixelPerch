# Builds the program that is handed out. Rust's own library is built along
# with it, for size and without what the app never uses (it can write a report
# of every step before a crash): 300 KB less of 3.3 MB. The texts of Rust's own
# crash messages are left out too, as nobody could ever see them: 110 KB. A crash
# still ends the app at once, and Windows notes it as before. All that needs Rust's
# source (rustup component add rust-src); without it, it is an ordinary build.
#
# Dot-source it, then: Build-Small x86_64-pc-windows-msvc
# The program is in <target dir>\<target>\release.
function Build-Small([string]$Target, [string[]]$More = @()) {
    $build = @('build', '--release', '--target', $Target) + $More
    if (Test-Path (Join-Path (rustc --print sysroot) 'lib\rustlib\src\rust\library\Cargo.lock')) {
        # Building the library is still marked as unfinished in Rust; the
        # compiler is the ordinary one.
        $env:RUSTC_BOOTSTRAP = '1'
        $build += '-Zbuild-std=std,panic_abort', '-Zbuild-std-features=optimize_for_size'
        # Added to the flags in .cargo\config.toml, not in their place.
        $build += '-Zpanic-immediate-abort', '--config', "profile.release.panic='immediate-abort'"
        $build += '--config', "target.$Target.rustflags=['-Zlocation-detail=none']"
    } else {
        Write-Host 'Without rust-src: the program is about 400 KB larger'
    }
    try { & cargo $build } finally { Remove-Item Env:RUSTC_BOOTSTRAP -ErrorAction SilentlyContinue }
}
