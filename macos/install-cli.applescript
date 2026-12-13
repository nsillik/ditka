-- SPDX-License-Identifier: GPL-3.0-or-later
try
    do shell script "/bin/mkdir -p /usr/local/bin && /bin/ln -s /Applications/Ditka.app/Contents/MacOS/ditka /usr/local/bin/" with administrator privileges with prompt "Ditka needs permission to install the command-line tool in /usr/local/bin."
on error number -128
    return "cancelled"
end try
return "installed"
