@echo off
REM Edit the key below (12+ characters) before first use.
set POS_KEY=change-me-please-123
noct run stdlib/strings/string.nv stdlib/net/http/request.nv stdlib/net/http/response.nv stdlib/db/sqlite.nv stdlib/env/variables.nv lib/main.nv
