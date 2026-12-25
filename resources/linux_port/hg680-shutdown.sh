#!/bin/sh
# Graceful shutdown/reboot through Rust supervisor (SIGTERM services -> sync -> kernel).
# Usage: hg680-shutdown [poweroff|reboot]   (default poweroff)
exec /usr/local/bin/hg680-supervisor shutdown "${1:-poweroff}"
