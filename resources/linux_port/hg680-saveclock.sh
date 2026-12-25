#!/bin/sh
# Called by BusyBox ntpd -S after stepping time / every 11 minutes.
date +%s > /data/.hg680/last_time 2>/dev/null || true
