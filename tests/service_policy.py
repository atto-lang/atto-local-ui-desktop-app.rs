#!/usr/bin/env python3
"""Static service policy gate; not live systemd lifecycle evidence."""
from pathlib import Path
import configparser
import shlex
root=Path(__file__).resolve().parents[1]
p=configparser.ConfigParser(interpolation=None,strict=True)
p.optionxform=str
p.read(root/'packaging/systemd/atto-locald.service')
u,s,i=p['Unit'],p['Service'],p['Install']
assert (u['StartLimitIntervalSec'],u['StartLimitBurst'])==('60','5')
assert s['Type']=='exec' and s['Restart']=='on-failure' and s['RestartSec']=='2s'
assert s['RuntimeDirectory']=='atto-locald' and s['RuntimeDirectoryPreserve']=='yes'
assert s['StateDirectory'].split()==['atto-locald','atto-locald/spool']
assert s['RuntimeDirectoryMode']==s['StateDirectoryMode']=='0700' and s['UMask']=='0077'
assert s['NoNewPrivileges']=='yes' and s['KillSignal']=='SIGINT' and s['TimeoutStopSec']=='15s'
assert 'User' not in s and 'Group' not in s and 'ExecStartPre' not in s
assert set(s['UnsetEnvironment'].split())=={'ATTO_LOCALD_TOKEN','ATTO_LOCALD_TOKEN_FILE','ATTO_LOCALD_SOCKET','ATTO_LOCALD_PRODUCER_SOCKET','ATTO_LOCALD_PRODUCER_TOKEN'}
assert shlex.split(s['ExecStart'])==['%h/.local/bin/atto-locald','--runtime-dir','%t/atto-locald','--log','%S/atto-locald/spool','--db','%S/atto-locald/events.sqlite','--token-file','%S/atto-locald/subscriber.token']
assert 'Environment' not in s and 'EnvironmentFile' not in s
assert i['WantedBy']=='default.target'
print('PASS Linux user-service static policy (not live manager)')
