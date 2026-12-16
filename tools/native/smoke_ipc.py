#!/usr/bin/env python3
"""Native backend lifecycle/configuration/log integration, isolated from user data."""
import argparse
import json
import os
from pathlib import Path
import signal
import subprocess
import tempfile
import time


def wait_until(check, message):
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        if check():
            return
        time.sleep(0.05)
    raise AssertionError(message)


def main():
    parser=argparse.ArgumentParser();parser.add_argument('binary',type=Path);args=parser.parse_args()
    binary=str(args.binary.resolve())
    cli_binary=args.binary.resolve().with_name('netmate-cli'+('.exe' if os.name=='nt' else ''))
    version=subprocess.check_output([binary,'--version'],text=True)
    if 'controlled OS adapter'not in version:raise SystemExit('Integration requires the separately built test-driver agent')
    with tempfile.TemporaryDirectory(prefix='netmate-native-ipc-')as profile:
        env=dict(os.environ,NETMATE_DATA_DIR=profile,XDG_CONFIG_HOME=str(Path(profile,'config')))
        def request(op,body=None):
            command={'op':op}
            if body is not None:command['args']=body
            result=subprocess.run([binary,'--request',json.dumps(command)],env=env,capture_output=True,encoding='utf-8',timeout=20)
            if result.returncode:raise RuntimeError(result.stderr)
            return json.loads(result.stdout)

        def run_cli(*command, timeout=20):
            return subprocess.run(
                [str(cli_binary), *command], env=env, stdin=subprocess.DEVNULL,
                capture_output=True, encoding="utf-8", timeout=timeout,
            )

        def cli_request(*command):
            result = run_cli(*command, "--json")
            assert result.returncode == 0, result.stderr
            response = json.loads(result.stdout)
            assert response["ok"] is True, response
            return response["data"]

        def cli_error(*command, code, exit_code, timeout=20):
            result = run_cli(*command, "--json", timeout=timeout)
            assert result.returncode == exit_code, (result.returncode, result.stderr)
            response = json.loads(result.stderr)
            assert response["ok"] is False, response
            assert response["error"]["code"] == code, response
            return response["error"]

        with tempfile.TemporaryFile()as log:
            agent=subprocess.Popen([binary,'--background'],env=env,stdout=log,stderr=log)
            try:
                for _ in range(100):
                    try:request('snapshot');break
                    except Exception:
                        if agent.poll()is not None:raise RuntimeError('Test agent exited')
                        time.sleep(.05)
                else:raise RuntimeError('Agent IPC unavailable')
                for _ in range(10):subprocess.run([binary,'--background'],env=env,check=True,timeout=10,stdout=subprocess.DEVNULL)
                assert cli_request('status')['running'] is True

                # Unix can pause the isolated agent while its socket stays open.
                if os.name == "posix":
                    agent.send_signal(signal.SIGSTOP)
                    try:
                        cli_error("status", code="BACKEND_TIMEOUT", exit_code=6, timeout=12)
                    finally:
                        agent.send_signal(signal.SIGCONT)
                    assert cli_request("status")["running"] is True

                wait_until(
                    lambda: cli_request("status")["snapshot"]["phase"] == "offline",
                    "Controlled backend never reached the offline phase",
                )
                diagnosis = cli_request("doctor")
                assert diagnosis["healthy"] is False
                assert diagnosis["snapshot"]["phase"] == "offline"
                assert any(check["name"] == "internet" and check["status"] == "error"
                           for check in diagnosis["checks"])

                config_text = run_cli("config", "show")
                assert config_text.returncode == 0, config_text.stderr
                assert json.loads(config_text.stdout) == cli_request("config", "show")
                for command in (("settings", "get", "enableHeartbeat"),
                                ("config", "get", "settings.enableHeartbeat")):
                    enabled = run_cli(*command)
                    assert enabled.returncode == 0, enabled.stderr
                    assert enabled.stdout.strip() == "true"

                cli_error("account", "add", "--username", "student",
                          code="INTERACTIVE_TTY_REQUIRED", exit_code=4)
                assert cli_request('account','list')['accounts']==[]
                assert cli_request('wifi','list')['rules']==[]
                config=request('config');old=config.copy();config['settings']['autoUpdate']=False
                saved=request('save_config',config);assert saved['revision']>old['revision']
                updated=cli_request('settings','set','heartbeatIntervalSeconds','45')
                assert updated['settings']['heartbeatIntervalSeconds']==45
                assert cli_request('settings','get','heartbeatIntervalSeconds')==45
                assert cli_request('settings','get','settings.heartbeatIntervalSeconds')==45
                merged=cli_request('settings','set','notificationSettings','{"wifiDisconnected":false}')
                assert merged['settings']['notificationSettings']['wifiDisconnected'] is False
                assert merged['settings']['notificationSettings']['reconnectFailed'] is True
                cli_error("settings", "set", "heartbeatIntervalSeconds", "9999",
                          code="CONFIG_INVALID", exit_code=6)
                stale=subprocess.run([binary,'--request',json.dumps({'op':'save_config','args':old})],env=env,capture_output=True,timeout=20)
                assert stale.returncode!=0,'stale configuration was accepted'

                update = cli_request("update", "check")
                assert update["available"] is False and update["currentVersion"]
                assert request("update_check") is None

                logout = cli_error("logout", "--yes", code="LOGOUT_INCOMPLETE", exit_code=6)
                assert logout["details"] == {"paused": True, "logoutConfirmed": False}
                assert cli_request("status")["snapshot"]["paused"] is True
                on_disk = json.loads(Path(profile, "config-v1.json").read_text(encoding="utf-8"))
                assert on_disk["settings"]["autoAuthPaused"] is True

                login = cli_request("login", "--yes")
                assert login == {"accepted": True, "action": "login_started"}
                wait_until(
                    lambda: cli_request("status")["snapshot"]["phase"] == "failed",
                    "The test login should fail after the CLI acknowledges it",
                )
                login_text = run_cli("login", "--yes")
                assert login_text.returncode == 0 and "status" in login_text.stdout
                wait_until(
                    lambda: cli_request("logs", "list", "--level", "error", "--since", "24h",
                                        "--keyword", "failed")["total"] > 0,
                    "An unsuccessful login did not appear in the error logs",
                )
                recent = cli_request("logs", "list", "--since", "24h", "--keyword", "failed")
                assert any(entry["level"] == "error" for entry in recent["entries"])

                account_config=request('config')
                account_config['accounts'].append({'id':'cli-smoke-account','name':'Smoke','username':'smoke-user','isp':'campus','serverUrl':'http://10.10.102.50:801','hasPassword':False})
                account_config['currentAccountId']='cli-smoke-account'
                request('save_config',account_config)
                listed=cli_request('account','list')
                assert listed['accounts'][0]['id']=='cli-smoke-account' and not listed['accounts'][0]['hasPassword']
                cli_request('account','update','cli-smoke-account','--name','Updated smoke account')
                assert cli_request('account','list')['accounts'][0]['name']=='Updated smoke account'
                before = cli_request("config", "show")
                change_server = (
                    "account", "update", "cli-smoke-account", "--server-url", "https://portal.invalid",
                )
                cli_error(*change_server, code="CONFIRMATION_REQUIRED", exit_code=4)
                cli_error("account", "update", "cli-smoke-account", "--server-url", "invalid-url", "--yes",
                          code="CONFIG_INVALID", exit_code=6)
                assert cli_request("config", "show") == before
                confirmed = cli_request(*change_server, "--yes")
                assert confirmed["accounts"][0]["serverUrl"] == "https://portal.invalid"
                cli_request('account','use','cli-smoke-account','--yes')
                assert isinstance(request('scan'),list)
                cli_request('wifi','add','Test WiFi','--requires-auth','false','--auto-connect','false','--account-id','cli-smoke-account')
                rule=cli_request('wifi','list')['rules'][0]
                assert rule['ssid']=='Test WiFi' and rule['linkedAccountIds']==['cli-smoke-account']
                cli_request('wifi','update',rule['id'],'--priority','5','--clear-account-ids','--yes')
                updated_rule=cli_request('wifi','list')['rules'][0]
                assert updated_rule['priority']==5 and updated_rule['linkedAccountIds']==[]
                connect_reply=cli_request('wifi','connect',rule['id'],'--yes')
                assert connect_reply['accepted'] is True and connect_reply['action']=='connect_started' and 'connected' not in connect_reply
                cli_request('wifi','remove',rule['id'],'--yes')
                cli_request('account','remove','cli-smoke-account','--yes')
                assert cli_request('account','list')['accounts']==[]
                assert cli_request("retry", "--yes") == {"accepted": True, "action": "retry_started"}
                request('stop_recovery')
                state=request('snapshot');assert not state['authenticated'] and not state['internetReachable']
                page=request('logs',{'limit':2});assert len(page['entries'])<=2 and 'total'in page
                export=Path(request('export_logs',{'format':'json','query':{}})['path'])
                assert json.loads(export.read_text(encoding="utf-8"))["entries"]
                user_files = [
                    export.with_name("netmate-logs-notes.txt"),
                    export.with_name("netmate-logs-123.json"),
                    export.with_name("netmate-logs-123.txt"),
                ]
                for user_file in user_files:
                    user_file.write_text("NetMate notes\n", encoding="utf-8")
                user_directory = export.with_name("netmate-logs-456.json")
                user_directory.mkdir()
                text_export = Path(cli_request("logs", "export", "--yes", "--format", "text")["path"])
                assert "NetMate " in text_export.read_text(encoding="utf-8")
                assert not export.exists()
                cli_export = Path(cli_request("logs", "export", "--yes", "--format", "json")["path"])
                assert json.loads(cli_export.read_text(encoding="utf-8"))["entries"]
                assert not text_export.exists()
                for user_file in user_files:
                    assert user_file.read_text(encoding="utf-8") == "NetMate notes\n"
                assert user_directory.is_dir()

                cli_error("logs", "clear", code="CONFIRMATION_REQUIRED", exit_code=4)
                cli_request('logs','clear','--yes')
                assert request('logs',{})['generation']>page['generation']
                cli_request('agent','stop','--yes')
                assert cli_request('status')['running'] is False
                agent.wait(timeout=10);assert agent.returncode==0
            finally:
                if agent.poll()is None:
                    agent.terminate()
                    try:
                        agent.wait(timeout=10)
                    except subprocess.TimeoutExpired:
                        agent.kill()
                        agent.wait(timeout=5)
    print('Native IPC/config/log lifecycle integration passed')
if __name__=='__main__':main()
