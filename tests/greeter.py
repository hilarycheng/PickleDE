"""Fail closed. A nested seat has no access to the host display, audio, login daemon or system bus."""
import argparse
import hashlib
import shutil
import stat
import pwd
from contextlib import ExitStack
from io import BytesIO
import socket
import struct
from PIL import Image
import json
import os
from pathlib import Path
import subprocess as sp
import sys
import tempfile
import time

ROOT = Path.cwd()
TARGET = ROOT / 'target'
BIN = TARGET / 'release'
GATES = ('build', 'auth', 'config', 'security', 'power', 'radio', 'layout', 'pixels',
         'keyboard', 'pointer', 'handoff', 'resources', 'settings', 'debconf')
PHYSICAL = ('dedicated-account', 'physical-seat', 'pam', 'logout', 'fallback', 'target-budget', 'audio-device')


def run(*args, **kw):
    return sp.run(args, check=True, timeout=1200, **kw)


def build():
    manifest = 'rust/greeter/Cargo.toml'
    run('scripts/build-session')
    seat = run('cargo', 'test', '--locked', '--offline', '--features', 'standalone',
               '--bin', 'picklede', '--no-run', '--message-format=json', stdout=sp.PIPE)
    [driver] = [v['executable'] for v in map(json.loads, seat.stdout.splitlines()) if v.get('executable')]
    passed('build')
    result = run('cargo', 'test', '--locked', '--offline', '--release', '--manifest-path',
                 manifest, '--', '--test-threads=1', stdout=sp.PIPE).stdout.decode()
    (out / 'unit.log').write_text(result)
    for gate in ('auth', 'config', 'security', 'power', 'radio'):
        assert any('test ' in line and f'{gate}::tests::' in line and line.endswith(' ... ok')
                   for line in result.splitlines()), gate
        passed(gate)
    assert 'test tests::settings_snapshot ... ok' in result
    return driver


def passed(name):
    assert name in gates
    gates[name] = 'PASS'
    print('PASS', name, flush=True)


def main():
    global out, gates
    p = argparse.ArgumentParser()
    mode = p.add_mutually_exclusive_group(required=True)
    mode.add_argument('--fixture', action='store_true')
    mode.add_argument('--native', action='store_true')
    p.add_argument('--all', action='store_true', required=True)
    p.add_argument('--candidate', action='store_true')
    args = p.parse_args()
    if not __debug__ or os.geteuid() == 0 or (args.native and args.candidate):
        p.error('Run unprivileged with assertions enabled. Only a fixture run may stage a candidate.')
    assert __debug__ and len(os.sched_getaffinity(0)) == 1
    out = Path(tempfile.mkdtemp(prefix='greeter-', dir=TARGET))
    print('Evidence', out, flush=True)
    gates = dict.fromkeys(GATES + PHYSICAL if args.native else GATES, 'UNKNOWN')
    try:
        driver = build()
        run('/usr/bin/python3', '-I', 'tests/greeter_debconf.py', ROOT/'session/debconf', out/'debconf.log')
        passed('debconf')
        keyboard_only(driver)
        stress(driver)
        exercise(driver)
        if args.fixture:
            if args.candidate and all(x == 'PASS' for x in gates.values()):
                gates['candidate'] = 'UNKNOWN'
                candidate()
                passed('candidate')
        else:
            native()
    except Exception as e:
        gates['execution'] = 'FAIL'
        print(type(e).__name__, str(e)[:300], file=sys.stderr)
        raise
    finally:
        report = dict(cases=gates, mode='fixture' if args.fixture else 'native',
                      physical={k:gates.get(k,'UNKNOWN') for k in PHYSICAL},
                      release_ready=args.native and all(x=='PASS' for x in gates.values()))
        (out / 'report.json').write_text(json.dumps(report, indent=2))
        print(json.dumps(report), flush=True)
    return 0 if all(v == 'PASS' for v in gates.values()) else 1


def wait(probe, seconds=10):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        result = probe()
        if result:
            return result
        time.sleep(.015)
    raise TimeoutError('No matching native event')


def stop(p):
    if p.poll() is None:
        p.terminate()
        try:
            p.wait(timeout=3)
        except sp.TimeoutExpired:
            p.kill()
            p.wait()


class Seat:
    def __init__(self, stack, driver, size, scale, **changes):
        self.root = r = Path(stack.enter_context(tempfile.TemporaryDirectory(dir='/tmp')))
        env = dict(PATH='/usr/bin:/bin', LANG='C.UTF-8', LIBGL_ALWAYS_SOFTWARE='1', LP_NUM_THREADS='1',
                   HOME=str(r), TMPDIR=str(r), XDG_RUNTIME_DIR=str(r), XDG_CONFIG_HOME=str(r / 'config'),
                   PICKLEDE_OUTPUT_SIZE=size, PICKLEDE_TEST_SEAT=str(r), PICKLEDE_RENDERER='pixman',
                   DBUS_SYSTEM_BUS_ADDRESS='unix:path=/dev/null', DBUS_SESSION_BUS_ADDRESS='unix:path=/dev/null',
                   PULSE_SERVER='unix:/dev/null', GSETTINGS_BACKEND='memory')
        log = stack.enter_context((out / 'process.log').open('ab'))
        self.parent = sp.Popen([driver, '--ignored', '--exact', 'seat_driver::private_seat',
                                '--test-threads=1', '--nocapture'], env=env, stdin=sp.PIPE, stdout=log, stderr=log)
        stack.callback(self.parent.stdin.close)
        stack.callback(stop, self.parent)
        wait(lambda: (r / 'picklede-0').is_socket())
        self.env = dict(env, WAYLAND_DISPLAY='picklede-0')
        self.env.pop('PICKLEDE_TEST_SEAT')
        (r / 'sessions').mkdir(mode=0o700)
        if changes.get('session')=='PickleDE.desktop':
            (r/'bundled').mkdir(mode=0o700)
            (r/'bundled/PickleDE.desktop').write_bytes((ROOT/'session/PickleDE-greeter.desktop').read_bytes())
        else:
            (r/'sessions/PickleDE.desktop').write_bytes((ROOT/'session/PickleDE.desktop').read_bytes())
        (r / 'sessions/mesa-unified.desktop').write_text(
            '[Desktop Entry]\nType=Application\nName=Mesa Unified\nExec=/usr/local/bin/mesa-unified-session\nTryExec=/opt/sway-1.10.1/bin/sway\n')
        (r / 'sessions/sway-new-mesa.desktop').write_text('[Desktop Entry]\nType=Application\nName=Invalid\nExec=/bin/sh\n')
        self.cfg = dict(greeting='Welcome', clock='follow', panel='long', session='PickleDE.desktop',
                        account='fixture', colors=['1c1a19', 'f6f1e9', 'e6b786', '39322e'],
                        wallpaper='solid', placement='fill', scale=scale, radio=True,
                        station=0, volume=80, owner=os.getuid(), motion=True)
        if "fixture_accounts" in changes:
            (r / "accounts.json").write_text(json.dumps(changes.pop("fixture_accounts")))
        self.cfg.update(changes)
        (r / 'login.json').write_text(json.dumps(self.cfg))
        for method, value in [('CanPowerOff', 'yes'), ('CanReboot', 'yes'), ('CanSuspend', 'challenge')]:
            (r / method).write_text(value)
        self.auth = self.socket(stack, 'greetd')
        self.radio = self.socket(stack, 'radio')
        start = time.monotonic()
        self.server = sp.Popen([BIN / 'picklede', '--greeter', '--nested'],
                               env=dict(self.env, PICKLEDE_GREETER_FIXTURE=str(r)),
                               stdin=sp.DEVNULL, stdout=log, stderr=log)
        stack.callback(stop, self.server)
        self.state()
        self.startup = time.monotonic() - start
        self.log = log
        assert not (r / 'picklede-1').exists()
        if self.cfg['radio']:
            self.reply(b'?', b'S')
            self.state(ready=True)

    def socket(self, stack, name):
        sock = stack.enter_context(socket.socket(socket.AF_UNIX))
        sock.bind(str(self.root / (name + '.sock')))
        sock.listen(4)
        sock.settimeout(6)
        return sock

    def reply(self, expected, response):
        with self.radio.accept()[0] as s:
            s.settimeout(2)
            assert s.recv(16) == expected
            s.sendall(response)

    def state(self, **wanted):
        def check():
            assert self.server.poll() is None and self.parent.poll() is None
            path = self.root / 'state.json'
            if path.exists():
                data = json.loads(path.read_text())
                if all(data.get(k) == v for k, v in wanted.items()):
                    return data
        try:
            return wait(check, 8)
        except TimeoutError:
            raise AssertionError((wanted, (self.root / 'state.json').read_text()[:900]))

    def send(self, *lines):
        self.parent.stdin.write(('\n'.join(lines) + '\n').encode())
        self.parent.stdin.flush()

    def key(self, *keys):
        for code in keys:
            self.send(f'key {code} 1', f'key {code} 0')

    def click(self, what):
        if what:
            x, y, w, h = self.state()['items'][what]
            x, y = x+w//2, y+h//2
        else:
            x = y = 5
        self.send(f'move {x} {y}', 'button 272 1', 'button 272 0')

    def shot(self, name, check=None):
        def observe():
            pic = sp.check_output([BIN / 'picklede', '--ctl', 'screenshot'], env=self.env, timeout=8)
            im = Image.open(BytesIO(pic)).convert('RGB')
            if not check or check(im):
                (out / (name + '.png')).write_bytes(pic)
                return im
        return wait(observe, 15)


def receive(conn):
    def read(n):
        buf = b''
        while len(buf) < n:
            data = conn.recv(n-len(buf))
            assert data
            buf += data
        return buf
    length, = struct.unpack('=I', read(4))
    assert 0 < length <= 16384
    return json.loads(read(length))


def reply(conn, kind, **kwargs):
    body = json.dumps(dict(type=kind, **kwargs)).encode()
    conn.sendall(struct.pack('=I', len(body)) + body)


def begin(s, account="fixture", alternate=False, caps=False):
    s.key(30, 48, 32 if alternate else 46, 28)
    conn = s.auth.accept()[0]
    conn.settimeout(4)
    assert receive(conn) == dict(type='create_session', username=account)
    reply(conn, 'auth_message', auth_message_type='secret', auth_message='Password')
    expected = "abd" if alternate else "abc"
    assert receive(conn) == dict(type="post_auth_message_response", response=expected.upper() if caps else expected)
    return conn


def memory(s):
    pid = s.server.pid
    [child] = Path(f'/proc/{pid}/task/{pid}/children').read_text().split()
    sample = dict(kib=0, fds=0, ticks=0)
    for proc, name in [(pid, 'picklede'), (child, 'picklede-greeter')]:
        root = Path(f'/proc/{proc}')
        assert (root/'comm').read_text().strip() == name[:15]
        assert not (root/'task'/str(proc)/'children').read_text().strip() or proc == pid
        sample['kib'] += int((root/'status').read_text().split('VmRSS:')[1].split()[0])
        sample['ticks'] += sum(map(int, (root/'stat').read_text().split()[13:15]))
        if proc == pid:
            sample['fds'] += len(list((root/'fd').iterdir()))
    return sample


def geometry(s, case):
    state = s.state()
    rows = state['items']
    w, h = state['size']
    assert state['focus'] == 'Password' and state['entries'] == 2
    for key, (x, y, width, height) in rows.items():
        assert 0 <= x < x+width <= w and 0 <= y < y+height <= h and height >= 30, key
    column = [rows[k] for k in ('Session','Password','Login')]
    assert len({(r[0],r[2]) for r in column}) == 1
    assert all(a[1]+a[3]+20 < b[1] for a,b in zip(column, column[1:]))
    x,y,bw,bh = rows['Login']
    key = tuple(bytes.fromhex(s.cfg['colors'][2]))
    im = s.shot(case, lambda pic: pic.getpixel((x+bw//6,y+bh//2)) == key)
    assert im.size == (w,h)
    bg = tuple(bytes.fromhex(s.cfg['colors'][0]))
    if s.cfg['wallpaper']=='solid':
        assert im.getpixel((3,3))==bg
    for k, (x,y,bw,bh) in rows.items():
        crop = im.crop((x+4,y+4,x+bw-4,y+bh-4))
        assert len(crop.getcolors(100000) or [])>10, (case,k)
        if k in ('Session','Password','Login'):
            outer = im.getpixel((x-7,y+bh//2))
            assert im.getpixel((x+6,y+bh//2)) != outer
            assert im.getpixel((x+bw-6,y+bh//2)) != outer
    state['effective_scale'] = round(column[0][2]/360, 3)
    state['requested_scale'] = s.cfg['scale']/100
    assert abs(min(w/460,h/560,state['requested_scale'])-state['effective_scale']) < .003
    (out/f'{case}.json').write_text(json.dumps(state,indent=2))
    print('PASS',case,flush=True)


def interactions(s):
    s.click('Password')
    s.key(58)
    s.state(caps=True)
    s.shot('caps', lambda im: im.crop((460,456,610,474)).getbbox() and len(im.crop((460,456,610,474)).getcolors(10000))>10)
    s.key(58,15)
    s.state(caps=False,focus='Login')
    s.click('Other')
    s.state(other=True,focus='User')
    s.key(45,28)
    s.state(focus='Password')
    with begin(s,'x') as c:
        s.key(1)
        assert receive(c)['type']=='cancel_session'
    s.state(empty=True,busy=False)
    s.click('Other')
    s.state(other=False)
    with begin(s) as c:
        c.close()
    s.state(empty=True,error='Login interrupted. Try again.')
    with begin(s) as c:
        reply(c,'error',error_type='auth_error',description='rejected')
        assert receive(c)['type']=='cancel_session'
    s.state(bounce=True,empty=True,focus='Password')
    s.state(bounce=False,error='Incorrect password. Try again.')
    s.shot('failure',lambda im: (255,158,143) in [c for n,c in im.crop((460,459,800,491)).getcolors(20000)])
    s.key(1)
    s.click('Power')
    state=s.state(menu='Power')
    assert 'Row(2)' not in state['items']
    s.click(None)
    s.state(menu='None')
    s.key(28)
    s.state(menu='Power')
    s.key(1)
    s.state(menu='None')
    action=s.root/'power.action'
    assert not action.exists()
    s.click('Power')
    s.state(menu='Power')
    s.key(28)
    s.state(menu='Confirm(Restart)')
    (s.root/'CanReboot').write_text('challenge')
    s.click('Confirm')
    s.state(menu='None',ready=True,error='Power action denied.')
    assert not action.exists()
    s.click('Power')
    s.state(menu='Power')
    s.click('Row(0)')
    s.state(menu='Confirm(ShutDown)')
    s.click('Confirm')
    wait(action.exists)
    assert action.read_text()=='PowerOff'
    s.state(ready=True,menu='None')
    s.click('Radio')
    s.reply(b'P',b'P')
    s.state(playing=True)
    s.click('Radio')
    s.reply(b'S',b'S')
    s.state(playing=False)
    s.radio.close()
    s.click('Radio')
    s.state(ready=True,error='Radio unavailable.')
    s.click('Session')
    s.state(menu='Sessions')
    s.key(108,28)
    s.state(index=1,focus='Password',menu='None')
    assert b'abc' not in (out/'process.log').read_bytes()
    passed('keyboard')
    passed('pointer')
    resources(s)
    with begin(s) as c:
        reply(c,'success')
        assert receive(c)==dict(type='start_session',cmd=['/usr/local/bin/mesa-unified-session'],env=['XDG_SESSION_TYPE=wayland'])
        reply(c,'success')
        assert s.server.wait(timeout=6)==0
    passed('handoff')


def resources(s):
    before=memory(s)
    time.sleep(2)
    idle=memory(s)
    samples=[]
    for i in range(100):
        with begin(s) as c:
            reply(c,'error',error_type='auth_error',description='denied')
            assert receive(c)['type']=='cancel_session'
        s.state(busy=False,empty=True,error='Incorrect password. Try again.')
        s.click('Session')
        s.state(menu='Sessions')
        s.key(1)
        s.state(menu='None')
        s.click('Password')
        s.state(focus='Password')
        if i%10==9:
            samples.append(memory(s))
    cpu=(idle['ticks']-before['ticks'])/os.sysconf('SC_CLK_TCK')/2
    metrics=dict(startup_s=s.startup,idle_cpu=cpu,initial=before,cycles=samples)
    (out/'resources.json').write_text(json.dumps(metrics,indent=2))
    assert s.startup<10 and cpu<.25 and max(m['kib'] for m in samples)<192*1024
    assert samples[-1]['kib']-samples[0]['kib']<16384 and samples[-1]['fds']-samples[0]['fds']<4
    passed('resources')


def exercise(driver):
    with ExitStack() as stack:
        seat=Seat(stack,driver,'1280x720',100)
        geometry(seat,'1280x720-100')
        interactions(seat)
    for size in ('800x600','1280x720','1920x1080','3840x2160'):
        for scale in (100,125,150,200):
            if (size,scale)==('1280x720',100):
                continue
            with ExitStack() as stack:
                s=Seat(stack,driver,size,scale,greeting='歡迎登入 Hello '*7)
                geometry(s,f'{size}-{scale}')
    settings(driver)
    passed('layout')
    passed('pixels')


def settings_ui(driver):
    with ExitStack() as stack:
        s=Seat(stack,driver,'1280x720',100,radio=False,session='PickleDE.desktop')
        geometry(s,'desktop-start')
        s.click('Password')
        with begin(s) as c:
            reply(c,'success')
            assert receive(c)['cmd']==['/usr/libexec/picklede/bin/picklede-session','--login']
            reply(c,'success')
            assert s.server.wait(timeout=6)==0
        bindir=s.root/'bin'
        bindir.mkdir()
        shutil.copy(BIN/'picklede-preferences',bindir/'picklede-preferences')
        ctl=bindir/'picklede'
        ctl.write_text("""#!/usr/bin/python3 -I
import json,os,sys
if sys.argv[1:]!=['--ctl','query']:
    sys.exit(1)
print(json.dumps(dict(backend="direct",locked=False,windows=[],outputs=[dict(width=1280,height=720)])))
""")
        ctl.chmod(0o700)
        def windows():
            return json.loads(sp.check_output([BIN/'picklede','--ctl','query'],env=s.env,timeout=4))['windows']
        crops=[]
        for preview in (False,True):
            env=dict(s.env,GDK_BACKEND='wayland',GSK_RENDERER='cairo',GTK_A11Y='none',
                     PICKLEDE_SESSION='1',GDK_DEBUG='no-portals')
            if preview:
                env['PICKLEDE_PREVIEW_DIR']=str(s.root)
            p=sp.Popen([bindir/'picklede-preferences','--login-screen'],env=env,
                       stdin=sp.DEVNULL,stdout=s.log,stderr=s.log)
            stack.callback(stop,p)
            wait(lambda: any(w['title']=='PickleDE Settings' and w['rect'] for w in windows()))
            time.sleep(.4)
            im=s.shot('settings-preview' if preview else 'settings-login')
            crop=im.crop((380,75,1150,230))
            assert len(crop.getcolors(150000) or [])>100
            crops.append(digest(out/('settings-preview.png' if preview else 'settings-login.png')))
            stop(p)
            wait(lambda: not windows())
        assert crops[0]!=crops[1]
        assert not (s.root/'config/picklede/desktop.json').exists()


def settings(driver):
    for name, cfg in [
        ('hidden', dict(greeting='', radio=False, clock='off')),
        ('palette', dict(colors=['122330','ffffff','65cabe','24404f'], radio=False, clock='short')),
        ('wallpaper', dict(wallpaper='nightfall', placement='fit', clock='date', radio=False)),
    ]:
        with ExitStack() as stack:
            s = Seat(stack,driver,'1280x720',100,**cfg)
            state=s.state()
            assert 'Radio' not in state['items'] and not state['playing']
            geometry(s,name)
            if name=='hidden':
                assert state['clock']==''
                with Image.open(out/'hidden.png') as im:
                    assert len(im.crop((0,0,1280,55)).getcolors(1000))==1
                s.click('Other')
                s.state(other=True, focus='User')
                s.shot('other')
            elif name=='palette':
                assert len(state['clock'])==5
            else:
                assert state['clock'].count(':')==1
                s.shot('wallpaper',lambda im:len(im.crop((20,100,350,540)).getcolors(150000) or [])>100)
            s.radio.settimeout(.1)
            try:
                s.radio.accept()
            except TimeoutError:
                pass
            else:
                raise AssertionError('Unexpected radio connection')
    # Real helper and bridge must reject the caller before any privileged operation.
    with tempfile.TemporaryDirectory(dir='/tmp') as tmp:
        env=dict(HOME=tmp,XDG_RUNTIME_DIR=tmp,PATH='/usr/bin:/bin')
        result=sp.run([BIN/'picklede-greeter-config'],input=b'{}',stderr=sp.PIPE,env=env,timeout=4)
        assert result.returncode==1
        with ExitStack() as stack:
            a,b=socket.socketpair()
            stack.enter_context(a)
            stack.enter_context(b)
            result=sp.run([BIN/'picklede-panel','--radio-bridge'],stdin=a,stderr=sp.PIPE,env=env,timeout=4)
            assert result.returncode==1 and b'unauthorized caller' in result.stderr
        assert not list(Path(tmp).iterdir())
    settings_ui(driver)
    passed('settings')


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def candidate():
    # Use the normal packager on the already-tested build, entirely outside dist.
    with tempfile.TemporaryDirectory(dir=out) as tmp:
        temp=Path(tmp)
        env=dict(os.environ,PICKLEDE_RELEASE_DIR=str(BIN))
        run('scripts/package-session',temp/'base.deb',env=env)
        tree=temp/'tree'
        run('dpkg-deb','--raw-extract',temp/'base.deb',tree)
        # Stage a side-by-side package. Do not own the existing desktop or DM files.
        (tree/'usr/libexec').mkdir(parents=True,exist_ok=True)
        (tree/'opt/PickleDE').rename(tree/'usr/libexec/picklede')
        (tree/'opt').rmdir()
        shutil.rmtree(tree/'usr/share')
        entries=tree/'usr/share/picklede/wayland-sessions'
        entries.mkdir(parents=True)
        shutil.copyfile(ROOT/'session/PickleDE-greeter.desktop',entries/'PickleDE.desktop')
        (entries/'PickleDE.desktop').chmod(0o644)
        prefix=tree/'usr/libexec/picklede/bin'
        for name in ['picklede','picklede-panel','picklede-launcher','picklede-preferences','picklede-greeter','picklede-greeter-config']:
            shutil.copyfile(BIN/name,prefix/name)
            (prefix/name).chmod(0o755)
        extra={'org.picklede.greeter.policy':'usr/share/polkit-1/actions',
               'picklede-radio-bridge.socket':'usr/lib/systemd/user',
               'picklede-radio-bridge@.service':'usr/lib/systemd/user'}
        for name,dest in extra.items():
            folder=tree/dest
            folder.mkdir(parents=True,exist_ok=True)
            shutil.copyfile(ROOT/'session'/name,folder/name)
            (folder/name).chmod(0o644)
        for directory in tree.rglob('*'):
            if directory.is_dir():
                directory.chmod(0o755)
        hooks=ROOT/'session/debconf'
        for name in ('templates','config','postinst','prerm','postrm'):
            shutil.copyfile(hooks/name,tree/'DEBIAN'/name)
            (tree/'DEBIAN'/name).chmod(0o644 if name=='templates' else 0o755)
        shutil.copyfile(hooks/'configure-greetd',prefix.parent/'configure-greetd')
        (prefix.parent/'configure-greetd').chmod(0o644)
        control=tree/'DEBIAN/control'
        lines=control.read_text().splitlines()
        version=next(line.split()[1] for line in lines if line.startswith('Version:'))+'+greeter2~fixture'
        arch=next(line.split()[1] for line in lines if line.startswith('Architecture:'))
        control.write_text('\n'.join('Package: picklede-greeter' if line.startswith('Package:') else
                                     'Description: PickleDE isolated greeter test candidate' if line.startswith('Description:') else
                                     'Version: '+version if line.startswith('Version:') else
                                     line+', pkexec, debconf (>= 0.5), python3 (>= 3.11)' if line.startswith('Depends:') else line for line in lines)+'\n')
        control.chmod(0o644)
        tree.chmod(0o755)
        deb=temp/f'picklede-greeter_{version}_{arch}.deb'
        run('dpkg-deb','--root-owner-group','-Zgzip','-z5','--build',tree,deb)
        extracted=temp/'check'
        run('dpkg-deb','--raw-extract',deb,extracted)
        assert not (extracted/'opt').exists() and not (extracted/'usr/share/wayland-sessions').exists()
        assert not (extracted/'etc').exists()
        for name in ('templates','config','postinst','prerm','postrm'):
            assert digest(extracted/'DEBIAN'/name)==digest(hooks/name)
        assert digest(extracted/'usr/libexec/picklede/configure-greetd')==digest(hooks/'configure-greetd')
        run('/usr/bin/python3','-I','tests/greeter_debconf.py',extracted/'DEBIAN',out/'package-debconf.log')
        for name in ['picklede','picklede-greeter','picklede-preferences','picklede-panel','picklede-greeter-config']:
            file=extracted/'usr/libexec/picklede/bin'/name
            assert file.stat().st_mode & 0o7777 == 0o755
            assert digest(file)==digest(BIN/name)
        (out/'SHA256SUMS').write_text(f'{digest(deb)}  {deb.name}\n')
        deb.rename(out/deb.name)


def native():
    # Never drive the physical seat. Consume instrumented, root-owned machine observations only.
    path=Path('/run/picklede-acceptance/observations.json')
    if not path.is_file():
        return
    for item in (path,path.parent):
        info=item.lstat()
        assert info.st_uid==0 and not stat.S_ISLNK(info.st_mode) and not info.st_mode & 0o022
    assert path.stat().st_size < 1024*1024
    raw=json.loads(path.read_bytes())
    assert raw['boot']==Path('/proc/sys/kernel/random/boot_id').read_text().strip()
    assert 0<=time.time()-raw['timestamp']<3600
    assert raw['binary']==digest(BIN/'picklede-greeter')
    assert raw['compositor']==digest(BIN/'picklede')
    for name in ('picklede-greeter-config','picklede-panel','picklede-launcher','picklede-preferences'):
        assert raw['components'][name]==digest(BIN/name)
    assert raw['uid']==pwd.getpwnam('_greetd').pw_uid!=0
    assert set(raw['capabilities'])=={'CanSuspend','CanReboot','CanPowerOff'}
    for reply in raw['capabilities'].values():
        assert reply in ('yes','no','challenge','na')
    passed('dedicated-account')
    assert raw['seat']=='seat0' and raw['drm_frames']>0 and raw['libinput_events']>0
    passed('physical-seat')
    assert raw['pam_rejections']>0 and raw['pam_sessions']>=2
    assert len(set(raw['launched_sessions']))>=2
    passed('pam')
    assert raw['session_counts']==[1,0,1] and raw['seat_released']>0
    passed('logout')
    assert Path('/usr/sbin/gdm3').is_file() and raw['fallback_login_uid']>=1000
    passed('fallback')
    for metric in ('startup_ms','idle_cpu','pss_kib'):
        baseline=raw['baseline'][metric]
        assert baseline>0 and 0<=raw['greeter'][metric]<=baseline
    assert len(raw['failure_pss_kib'])>=100 and max(raw['failure_pss_kib'])<=raw['baseline']['pss_kib']
    passed('target-budget')
    assert raw['sink']
    for stage in ('desktop','final_logout','greeter','stop','play','desktop_return'):
        samples=raw['audio'][stage]
        assert len(samples)>=3
        for sample in samples:
            assert sample['sink']==raw['sink']
            if stage=='stop':
                assert sample['radio_streams']==0 and sample['peak']==0
            else:
                assert sample['radio_streams']==1 and sample['peak']>0
    passed('audio-device')


STRESS = ('caps-failure', 'caps-toggle', 'wrong-password', 'wrong-user', 'wrong-both',
          'radio-toggle', 'radio-failure', 'reduced-motion', 'success')
GATES += STRESS + ('keyboard-only',)


def trace(s):
    return [json.loads(line) for line in (s.root/'frames').read_text().splitlines()]


def measure(s):
    stats=s.root/'stats'
    stats.unlink(missing_ok=True)
    (s.root/'sample').touch()
    s.click('Password')
    wait(stats.exists)
    sample=json.loads(stats.read_text())
    smaps=sample.pop('smaps')
    pid=s.server.pid
    proc=Path(f'/proc/{pid}')
    [child]=(proc/f'task/{pid}/children').read_text().split()
    sample['threads']=len(list((proc/'task').iterdir()))+len(list(Path(f'/proc/{child}/task').iterdir()))
    for fd in (proc/'fd').iterdir():
        try:
            sample['sockets']+=os.readlink(fd).startswith('socket:')
            sample['fds']+=1
        except FileNotFoundError:
            continue
    parent=(proc/'smaps_rollup').read_text()
    for key in ('Rss','Pss','Private_Dirty'):
        for name,text in [('client',smaps),('server',parent)]:
            sample[name+'_'+key]=int(text.split('\n'+key+':')[1].split()[0])
    sample.update({k:v for k,v in memory(s).items() if k!='fds'})
    return sample


def toggle(s,on):
    s.click('Radio')
    op=b'P' if on else b'S'
    s.reply(op,op)
    s.state(ready=True,playing=on)


def cycle(s,case):
    frames=s.root/'frames'
    frames.write_bytes(b'')
    if case in ('caps-toggle','caps-failure'):
        s.key(58)
        s.state(caps=True)
        assert trace(s)[-1]['caps']>0
    if case.startswith('radio'):
        toggle(s,True)
        s.click('Password')
        s.state(focus='Password')
    if case not in ('caps-toggle','radio-toggle'):
        other=case in ('wrong-user','wrong-both')
        if other:
            s.click('Other')
            s.state(focus='User')
            s.key(45,28)
            s.state(focus='Password')
        with begin(s, 'x' if other else 'fixture', case in ('wrong-user', 'success'),
                   caps=case=='caps-failure') as c:
            if case=='success':
                s.state(busy=True)
                reply(c,'success')
                assert receive(c)['cmd']==['/opt/PickleDE/bin/picklede-session','--login']
                reply(c,'success')
                assert s.server.wait(timeout=6)==0
                return
            reply(c,'error',error_type='auth_error',description='denied')
            assert receive(c)['type']=='cancel_session'
        s.state(busy=False,empty=True,focus='Password',bounce=False,
                error='Incorrect password. Try again.',playing=case=='radio-failure')
        if other:
            s.click('Other')
            s.state(other=False)
    if case.startswith('caps'):
        s.key(58)
        s.state(caps=False)
        assert trace(s)[-1]['caps']==0
    if case.startswith('radio'):
        toggle(s,False)
    s.key(1)
    s.state(error='',busy=False)


def check_frames(case,frames):
    assert frames and max(f['buffers'] for f in frames)<=3
    assert len({f['login'] for f in frames if f['login'] is not None})<=1
    failed=[f for f in frames if f['error'].startswith('Incorrect') and f['edge'] is not None]
    if case in ('success','radio-toggle','caps-toggle'):
        assert not failed and not any(f['bounce'] for f in frames)
        return {}
    assert failed and failed[-1]['edge']==216
    if case=='caps-failure':
        assert failed[0]['caps']>0
    moves=[f['edge']-216 for f in failed if f['edge'] is not None]
    if case=='reduced-motion':
        assert set(moves)=={0} and not any(f['bounce'] for f in frames)
        return {}
    # Only visible displacement and return are required. Timing is diagnostic.
    assert any(moves) and moves[-1]==0, moves
    last=max(i for i,offset in enumerate(moves) if offset)
    ms=failed[last+1]['time']-failed[0]['time']
    return dict(ms=ms,offsets=moves)


def growth(samples):
    import statistics
    assert len(samples)==10
    trends={}
    for key in samples[0]:
        if key=='ticks':
            continue
        values=[m[key] for m in samples]
        delta=statistics.median(values[-3:])-statistics.median(values[:3])
        slope=statistics.linear_regression(range(10),values).slope
        limit=2 if key in ('threads','fds','sockets') else 8192
        trends[key]=dict(delta=delta,trend=round(slope*9,2),limit=limit,
                         passed=delta<limit and slope*9<limit)
    return dict(metrics=trends, passed=max(m['kib'] for m in samples)<192*1024
                and all(v['passed'] for v in trends.values()))


def stress(driver):
    for case in STRESS:
        samples=[]
        runs=[]
        path=out/(case+'.json')
        try:
            with ExitStack() as group:
                for i in range(1,101):
                    with ExitStack() as once:
                        if i==1 or case=='success':
                            s=Seat(once if case=='success' else group,driver,'800x600',100,
                                   radio=case.startswith('radio'),motion=case!='reduced-motion',clock='off')
                            (s.root/'stress').touch()
                            s.click('Password')
                            wait((s.root/'frames').exists)
                            if i==1:
                                start=measure(s)
                                time.sleep(.5)
                                idle=measure(s)
                                cpu=(idle['ticks']-start['ticks'])/os.sysconf('SC_CLK_TCK')/.5
                                assert cpu<.25
                        if case=='success' and i%10==0:
                            samples.append(measure(s))
                        cycle(s,case)
                        try:
                            record=check_frames(case,trace(s))
                        except (AssertionError, StopIteration, ValueError, IndexError) as error:
                            record=dict(failure=type(error).__name__,frames=trace(s))
                        runs.append(record)
                        if i%10==0:
                            if case!='success':
                                samples.append(measure(s))
                            path.write_text(json.dumps(dict(initial=start,idle_cpu=cpu,samples=samples,runs=runs)))
                            print(case,i,flush=True)
            assert len(runs)==100 and len(samples)==10
            result=growth(samples)
            (out/(case+'-growth.json')).write_text(json.dumps(result,indent=2))
            assert result['passed'], (case, result)
            failures = [i for i,r in enumerate(runs,1) if 'failure' in r]
            assert not failures, (case, failures)
            passed(case)
        except Exception:
            import traceback
            gates[case]='FAIL'
            traceback.print_exc()
            if case=='wrong-password' and not runs:
                raise


class KeyboardSeat(Seat):
    def send(self, *lines):
        assert all(line.startswith('key ') and len(line.splitlines())==1 for line in lines)
        super().send(*lines)

    def back(self):
        self.send('key 42 1','key 15 1','key 15 0','key 42 0')


def keyboard_only(driver):
    records=[]
    for i in range(100):
        with ExitStack() as stack:
            s=KeyboardSeat(stack,driver,'800x600',100,clock='off')
            s.state(focus='Password')
            # Wait for the parent to present the first frame before pressing Tab.
            s.shot('keyboard-start',lambda im: im.getpixel((260,463))==(230,183,134))
            # The nested host is an ordinary window on the disposable parent.
            # Give that window the seat before testing the guest's own focus.
            ctl=[BIN/'picklede','--ctl']
            [host]=json.loads(sp.check_output([*ctl,'query'],env=s.env))['windows']
            run(*ctl,'focus','window',str(host['id']),env=s.env,stdout=sp.DEVNULL)
            order=[]
            def press(code, focus, **wanted):
                if code=='back':
                    s.back()
                else:
                    s.key(code)
                s.state(focus=focus,**wanted)
                order.append(focus)
            for focus in ('Login','Radio','Power','Session','Other','Password'):
                press(15,focus)
            press('back','Other')
            press(28,'User',other=True)
            s.key(45)
            press(15,'Password')
            press('back','User')
            press('back','Other')
            press(57,'Password',other=False)
            press(15,'Login')
            press(15,'Radio')
            for key,op in [(57,b'P'),(28,b'S')]:
                s.key(key)
                s.reply(op,op)
                s.state(playing=op==b'P',ready=True)
            press(15,'Power')
            press(28,'Row(0)',menu='Power')
            press(108,'Row(1)')
            press(28,'Cancel',menu='Confirm(ShutDown)')
            press(15,'Confirm')
            press(1,'Power',menu='None')
            assert not (s.root/'power.action').exists()
            press(15,'Session')
            press(57,'Row(0)',menu='Sessions')
            press(108,'Row(1)')
            press(28,'Password',index=1,menu='None')
            with begin(s) as c:
                reply(c,'error',error_type='auth_error',description='denied')
                assert receive(c)['type']=='cancel_session'
            s.state(focus='Password',empty=True,error='Incorrect password. Try again.')
            with begin(s,alternate=True) as c:
                reply(c,'success')
                assert receive(c)['cmd']==['/usr/local/bin/mesa-unified-session']
                reply(c,'success')
                assert s.server.wait(timeout=6)==0
            records.append(order)
            (out/'keyboard-only.json').write_text(json.dumps(records))
            if (i+1)%10==0:
                print('keyboard-only',i+1,flush=True)
    assert len(records)==100
    passed('keyboard-only')


if __name__=='__main__':
    sys.exit(main())
