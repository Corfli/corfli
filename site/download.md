# Download

Corfli {{version}} for 64-bit x86 Linux and Windows.

## Arch Linux

```sh
$ curl -LO {{base}}/download/corfli-{{version}}-1-x86_64.pkg.tar.zst
$ sudo pacman -U corfli-{{version}}-1-x86_64.pkg.tar.zst
```

Remove it with `sudo pacman -R corfli`.

## Other Linux

One file with nothing else needed:

```sh
$ curl -LO {{base}}/download/corfli
$ chmod +x corfli
$ sudo mv corfli /usr/local/bin/
```

## Windows

Download [corfli-{{version}}-setup.exe](/download/corfli-{{version}}-setup.exe)
and run it (Windows 10 or 11, 64-bit). It installs Corfli for your account,
with no administrator rights needed, and puts it on your PATH; open a new
terminal and type `corfli`. On Windows, `corfli build` makes a `.exe`; add
`-l` to build a Linux program instead.

The installer isn't signed yet, so Windows may say it protected your PC:
choose **More info**, then **Run anyway**. Remove Corfli under Settings >
Apps, like any other program. Running a newer installer updates it.

Without the installer, `corfli.exe` is one file with nothing else needed.
This PowerShell puts it in the same place and on your PATH:

```powershell
mkdir "$env:LOCALAPPDATA\Programs\Corfli" -Force
curl.exe -Lo "$env:LOCALAPPDATA\Programs\Corfli\corfli.exe" {{base}}/download/corfli.exe
$p = [Environment]::GetEnvironmentVariable("Path", "User")
[Environment]::SetEnvironmentVariable("Path", "$p;$env:LOCALAPPDATA\Programs\Corfli", "User")
```

## Files

| file | size | sha256 |
|---|---|---|
| [corfli](/download/corfli) | {{size:corfli}} | `{{sha:corfli}}` |
| [corfli-{{version}}-1-x86_64.pkg.tar.zst](/download/corfli-{{version}}-1-x86_64.pkg.tar.zst) | {{size:corfli-{{version}}-1-x86_64.pkg.tar.zst}} | `{{sha:corfli-{{version}}-1-x86_64.pkg.tar.zst}}` |
| [corfli-{{version}}-setup.exe](/download/corfli-{{version}}-setup.exe) | {{size:corfli-{{version}}-setup.exe}} | `{{sha:corfli-{{version}}-setup.exe}}` |
| [corfli.exe](/download/corfli.exe) | {{size:corfli.exe}} | `{{sha:corfli.exe}}` |
