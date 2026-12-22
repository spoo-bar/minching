$ErrorActionPreference = 'Stop'

# Chocolatey runs as administrator, so it installs for everyone. Its uninstaller finds the
# installed app by itself.
Install-ChocolateyPackage -PackageName 'minching' -FileType 'exe' `
    -Url64bit '@URL@' -Checksum64 '@SHA256@' -ChecksumType64 'sha256' `
    -SilentArgs '/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /ALLUSERS'
