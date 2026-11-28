#!/usr/bin/env bash
# Nested deadlines must not detach from the admitted controller process group.
timeout() { command timeout --foreground "$@"; }
