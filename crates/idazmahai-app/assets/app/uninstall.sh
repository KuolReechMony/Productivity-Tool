#!/bin/sh
# Removes Idazmahai. Asks first whether to keep or delete your settings and your data.
set -eu
exec "$(dirname "$0")/idazmahai" uninstall "$@"
