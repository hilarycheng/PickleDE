"""Exercise the real Debconf dialog and maintainer scripts with a private database."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import tomllib

import pexpect

source, log = map(Path, sys.argv[1:])
assert __debug__ and os.geteuid() != 0
original = b'[terminal]\nvt = 7\n[default_session]\ncommand = "old"\nuser = "old"\n'
with tempfile.TemporaryDirectory() as tmp, log.open('w') as evidence:
    root = Path(tmp)
    config = root/'etc/greetd/config.toml'
    config.parent.mkdir(parents=True)
    config.parent.chmod(0o755)
    config.write_bytes(original)
    config.chmod(0o640)
    backup = config.with_name('config.toml.picklede-backup')
    helper = root/'usr/libexec/picklede/configure-greetd'
    helper.parent.mkdir(parents=True)
    shutil.copy(source/'configure-greetd' if source.name == 'debconf' else
                source.parent/'usr/libexec/picklede/configure-greetd', helper)
    rc = root/'debconf.conf'
    rc.write_text('Config: localconfig\nTemplates: localtemplates\n' + ''.join(
        f'\nName: local{name}\nDriver: File\nFilename: /{name}.dat\n'
        for name in ['config', 'templates']))
    env = dict(PATH='/usr/bin:/bin', HOME=tmp, TERM='xterm', LC_ALL='C',
               DEBCONF_SYSTEMRC='/debconf.conf', DEBCONF_PACKAGE='picklede-greeter',
               DPKG_ROOT=tmp, DEBIAN_FRONTEND='noninteractive', DEBIAN_PRIORITY='low')

    def invoke(script, action):
        subprocess.run([source/script, action], env=env, check=True, timeout=10)

    def select(use):
        child = pexpect.spawn(str(source/'postinst'), ['configure'], timeout=8,
                              env=dict(env, DEBIAN_FRONTEND='dialog', DEBCONF_RECONFIGURE='1'),
                              dimensions=(32, 110), encoding='utf-8')
        child.logfile_read = evidence
        try:
            child.expect_exact('Keep existing configuration')
            child.expect_exact('Use PickleDE Greeter')
            if use:
                child.send('\x1b[B')
            child.send('\r')
            child.expect(pexpect.EOF)
        finally:
            child.close()
        assert child.exitstatus == 0

    invoke('postinst', 'configure')
    assert config.read_bytes() == original and not backup.exists()
    select(False)
    rc.write_text('Reshow: 1\n' + rc.read_text())
    assert config.read_bytes() == original and not backup.exists()
    select(True)
    assert backup.read_bytes() == original
    changed = config.read_bytes()
    assert tomllib.loads(changed.decode()) == {'terminal': {'vt': 7}, 'default_session': {
        'command': '/usr/libexec/picklede/bin/picklede --greeter --direct', 'user': '_greetd'}}
    assert config.stat().st_mode & 0o777 == 0o640
    select(True)
    invoke('prerm', 'upgrade')
    assert config.read_bytes() == changed and backup.read_bytes() == original
    invoke('prerm', 'remove')
    assert config.read_bytes() == original and not backup.exists()
    invoke('postinst', 'configure')
    assert config.read_bytes() == original and not backup.exists()
    select(True)
    config.write_bytes(changed + b'# local edit\n')
    invoke('prerm', 'remove')
    assert config.read_bytes() == changed + b'# local edit\n' and backup.read_bytes() == original
    invoke('postrm', 'purge')
    evidence.write('PASS default, opt-in, repeat, upgrade, restore, local edit, purge\n')
