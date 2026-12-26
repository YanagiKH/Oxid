# Run Oxid offline

First program · [English](START.md) · [繁體中文](START_ZH.md) · [日本語](START_JP.md)

The `VERSION` file identifies this build. Verify the archive against a trusted checksum or signature before running anything inside it. Keep the original archive and its matching `.sha256` file together for installation or rollback.

## Check system requirements

Open `RUNTIME.json` in the extracted directory. Check `os` and `architecture`
against the destination computer. `x86_64` means 64-bit Intel or AMD and
`aarch64` means 64-bit ARM. The `libraries` list shows the libraries linked
directly by this executable. The operating system supplies these libraries.

On Linux, compare `getconf GNU_LIBC_VERSION` with
`highest_required_glibc_symbol_version`. The system must provide that version
or newer. Also check the dynamic loader at the path in `loader`. On macOS,
compare `sw_vers -productVersion` with `minimum_macos`. On Windows, use the
x64 archive on a system with the listed runtime components.

## Run a script

Extract the archive into a new directory. In that directory, save the following as `hello.ox`.

```oxid
fun main() {
    say "Hello, Oxid!";
}
```

On Linux or macOS, run `./oxid run hello.ox`. In Windows PowerShell, run `.\oxid.exe run hello.ox`. Both print `Hello, Oxid!`. Running scripts requires no Rust installation.

## Install or restore a version

Run the bundled installer from the extracted directory. The installer checks the archive against its checksum and replaces the executable in your user directory. Use the archive for the operating system and processor of the target computer.

On Linux or macOS, replace the example path with the path to your archive.

```sh
OXID_ARCHIVE=/media/usb/oxid-linux-x86_64.tar.gz sh install.sh
"$HOME/.local/bin/oxid" --version
```

On Windows x64, use PowerShell.

```powershell
.\install.ps1 -Archive "D:\oxid-windows-x86_64.zip"
& "$env:LOCALAPPDATA\Oxid\bin\oxid.exe" --version
```

Compare the reported version with `VERSION`. Add the installation directory to `PATH` to use `oxid` anywhere. To roll back, repeat the installation with the previous archive and its matching checksum.

## Optional tools

- Native builds require LLVM 19.1.7 with Clang, `opt` and LLD. Set `OXID_LLVM_BIN` to the directory containing those tools.
- On Linux, install the system C development files. On macOS, install the Xcode command line tools and macOS SDK. Run `oxid doctor --native` to check either setup.
- On Windows x64, use the Visual Studio 2022 x64 Native Tools Command Prompt with the C++ tools and Windows SDK.
- External programs need their own runtimes. For example, install Python to run Python scripts from Oxid.

Oxid is available under the MIT or Apache 2.0 license. See `LICENSE` and `LICENSE-APACHE`.
