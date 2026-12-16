#!/usr/bin/env python3
"""Native backend lifecycle/configuration/log integration, isolated from user data."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time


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
            result=subprocess.run([binary,'--request',json.dumps(command)],env=env,capture_output=True,text=True,timeout=20)
            if result.returncode:raise RuntimeError(result.stderr)
            return json.loads(result.stdout)
        def cli_request(*command):
            result=subprocess.run([str(cli_binary),*command,'--json'],env=env,capture_output=True,text=True,timeout=20)
            if result.returncode:raise RuntimeError(result.stderr)
            response=json.loads(result.stdout)
            if response.get('ok') is not True:raise RuntimeError(response)
            return response['data']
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
                prompt=subprocess.run([str(cli_binary),'account','add','--username','student','--json'],env=env,capture_output=True,text=True,timeout=20)
                assert prompt.returncode==4 and json.loads(prompt.stderr)['error']['code']=='INTERACTIVE_TTY_REQUIRED'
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
                invalid_setting=subprocess.run([str(cli_binary),'settings','set','heartbeatIntervalSeconds','9999','--json'],env=env,capture_output=True,text=True,timeout=20)
                assert invalid_setting.returncode==6 and json.loads(invalid_setting.stderr)['error']['code']=='CONFIG_INVALID'
                stale=subprocess.run([binary,'--request',json.dumps({'op':'save_config','args':old})],env=env,capture_output=True)
                assert stale.returncode!=0,'stale configuration was accepted'
                account_config=request('config')
                account_config['accounts'].append({'id':'cli-smoke-account','name':'Smoke','username':'smoke-user','isp':'campus','serverUrl':'http://10.10.102.50:801','hasPassword':False})
                account_config['currentAccountId']='cli-smoke-account'
                request('save_config',account_config)
                listed=cli_request('account','list')
                assert listed['accounts'][0]['id']=='cli-smoke-account' and not listed['accounts'][0]['hasPassword']
                cli_request('account','update','cli-smoke-account','--name','Updated smoke account')
                assert cli_request('account','list')['accounts'][0]['name']=='Updated smoke account'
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
                request('retry');time.sleep(.2);request('stop_recovery')
                state=request('snapshot');assert not state['authenticated'] and not state['internetReachable']
                page=request('logs',{'limit':2});assert len(page['entries'])<=2 and 'total'in page
                export=Path(request('export_logs',{'format':'json','query':{}})['path'])
                assert json.loads(export.read_text())['entries']
                cli_export=cli_request('logs','export','--yes','--format','json')
                assert json.loads(Path(cli_export['path']).read_text())['entries']
                confirmation=subprocess.run([str(cli_binary),'logs','clear','--json'],env=env,capture_output=True,text=True,timeout=20)
                assert confirmation.returncode==4 and json.loads(confirmation.stderr)['error']['code']=='CONFIRMATION_REQUIRED'
                cli_request('logs','clear','--yes')
                assert request('logs',{})['generation']>page['generation']
                cli_request('agent','stop','--yes')
                assert cli_request('status')['running'] is False
                agent.wait(timeout=10);assert agent.returncode==0
            finally:
                if agent.poll()is None:
                    agent.terminate();agent.wait(timeout=10)
    print('Native IPC/config/log lifecycle integration passed')
if __name__=='__main__':main()
