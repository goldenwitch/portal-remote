#!/usr/bin/env python3
# SPDX-License-Identifier: BUSL-1.1
"""Shows virtual machines with no desktop, and checks what the viewer sees against what each machine's own
monitor shows, as QEMU says, and what it types against what arrives.

    bench/linux.py [--keep <folder>] [<machine>...]

Each machine has a different graphics card, and boots Ubuntu's kernel. As many run side by side as there are
processors, without KVM where there is none. Needs, on Ubuntu 24.04: qemu-system-x86, ovmf, busybox-static, cpio, zstd, musl-tools,
linux-image-generic, and Rust's x86_64-unknown-linux-musl target. Reading the kernel needs root.
"""
import argparse
import concurrent.futures
import glob
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(HERE)
TARGET = 'x86_64-unknown-linux-musl'
SECONDS = 300


class Kind:
    """A machine: its graphics cards, the drivers its image has, and what the viewer is to be told of it."""

    def __init__(self, cards, drivers=(), uefi=False, displays=1, dark=0, hidden=0, old=False, draws='', slow=False, turned=False):
        self.cards, self.drivers, self.uefi = cards, drivers, uefi
        # How many displays can be seen, and how many cards are told of that can't be.
        self.displays, self.hidden = displays, hidden
        # How many of the displays show nothing until a desktop has started.
        self.dark = dark
        # Whether its desktop shows nothing for a while before it ends, or ends at once, as if it failed.
        self.slow = slow
        # Whether its driver is of the old kind, which no program can take the display over from.
        self.old = old
        # Whether its console is drawn a quarter turned, as on a panel that is built in sideways.
        self.turned = turned
        # Where in its memory the stand-in for a desktop draws.
        self.draws = draws


MACHINES = {
    'bochs': Kind(['VGA'], ['bochs']),
    'virtio, from the middle of its memory': Kind(['virtio-vga'], ['virtio-gpu'], draws='64 32'),
    'cirrus, in 16 bits': Kind(['cirrus-vga'], ['cirrus']),
    'cirrus, with a driver of the old kind': Kind(['cirrus-vga'], ['cirrusfb+mode_option=640x480-16@60'], old=True),
    'two cards': Kind(['VGA', 'bochs-display,id=second'], ['bochs'], displays=2, dark=1, slow=True),
    'two cards, one with no driver': Kind(['VGA', 'virtio-gpu-pci,id=second'], ['bochs'], hidden=1),
    'uefi, no driver for its card': Kind(['VGA'], uefi=True, slow=True),
    'turned': Kind(['VGA'], ['bochs'], turned=True),
    'no uefi, no driver': Kind(['VGA'], displays=0, hidden=1),
    'no graphics': Kind([], displays=0),
}

INIT = r'''#!/bin/busybox sh
/bin/busybox --install -s /bin; export PATH=/bin
mount -t proc p /proc; mount -t sysfs s /sys; mount -t devtmpfs d /dev
exec >/dev/ttyS0 2>&1 </dev/ttyS0; stty raw -echo
dmesg -n 1
for module in $(sed -n 's/.*modules=\([^ ]*\).*/\1/p' /proc/cmdline | tr , ' '); do insmod /lib/modules/${module%%+*}.ko $(echo "$module" | sed -n 's/^[^+]*+//p'); done
sleep 1; chvt 1
printf '\033[2J\033[H\033[31mred \033[32mgreen \033[34mblue\033[0m on the console\n' >/dev/tty1
(exec setsid sh -c 'echo $$ >/tmp/reader; while read -r line; do echo "TYPED $line" >/dev/ttyS0; done </dev/tty1') &
mkfifo /asked
while read -r line; do
  case $line in
    desktop*) bench $line & desktop=$! ;;
    fail) kill $desktop; echo "DONE fail" ;;
    end) touch /tmp/end; echo "DONE end" ;;
    lock) bench lock ;;
    unlock) bench unlock ;;
    graphics) bench graphics ;;
    console) bench console ;;
    words) printf '\033[2J\033[10;11Halpha bravo charlie\033[25;61Hdelta echo\033[14;1H' >/dev/tty1; echo "DONE words" ;;
    told) printf '\033[?1000h' >/dev/tty1; echo "DONE told" ;;
    pasting) bench pasting & pasting=$!; sleep 1; echo "DONE pasting" ;;
    rest) sleep 1; echo "DONE rest" ;;
    deaf) kill -STOP $(cat /tmp/reader); echo "DONE deaf" ;;
    # A key pressed while a paste waits can have the kernel wait for itself, so the other's ends first.
    heard) kill $pasting; sleep 1; kill -CONT $(cat /tmp/reader); echo "DONE heard" ;;
    fill) (printf '\033[2J\033[H'; for row in $(seq 29); do printf '%079d\r\n' $row; done) >/dev/tty1; echo "DONE fill" ;;
    untold) printf '\033[?1000l' >/dev/tty1; echo "DONE untold" ;;
    unplug*) for card in /sys/class/drm/card*-${line#unplug }; do echo off >$card/status; done; echo "DONE unplug" ;;
    events) bench events & ;;
    scroll) seq 200 >/dev/tty1; echo "DONE scroll" ;;
    pan) cd /sys/class/graphics/fb0; echo 640,960 >virtual_size; echo 0,100 >pan; echo "PAN $(cat pan)"; cd /; echo "DONE pan" ;;
    files) for file in /tmp/*.ppm; do [ -e "$file" ] && echo "FILE $file $(gzip -c "$file" | base64 | tr -d '\n')"; done; rm -f /tmp/*.ppm; echo "DONE files" ;;
    off) poweroff -f ;;
    *) echo "$line" >&3 ;;
  esac
done 3>/asked </dev/ttyS0 &
bench </asked
echo "the bench program ended"; poweroff -f
'''


def image(folder):
    """Builds the machines' initramfs, with the bench program and the drivers."""
    build = ['cargo', 'build', '--release', '--target', TARGET, '--example', 'bench']
    subprocess.run(build, cwd=REPO, check=True)
    kernel = sorted(glob.glob('/boot/vmlinuz-*-generic'), key=os.path.getmtime)[-1]
    root = f'{folder}/root'
    for name in ['bin', 'lib/modules', 'proc', 'sys', 'dev', 'tmp']:
        os.makedirs(f'{root}/{name}')
    shutil.copy('/bin/busybox', f'{root}/bin/busybox')
    shutil.copy(f'{REPO}/target/{TARGET}/release/examples/bench', f'{root}/bin/bench')
    orders = {}
    release = kernel.split('vmlinuz-')[1]
    for driver in sorted({driver for kind in MACHINES.values() for driver in kind.drivers}):
        order = orders[driver] = []
        name, _, option = driver.partition('+')
        ask = ['modprobe', '-S', release, '--show-depends', name]
        for line in subprocess.run(ask, check=True, capture_output=True, text=True).stdout.splitlines():
            how, path = line.split()[:2]
            name = os.path.basename(path).split('.')[0]
            if how == 'insmod':
                order.append(name)
                subprocess.run(['zstd', '-qdf', path, '-o', f'{root}/lib/modules/{name}.ko'], check=True)
        order[-1] += f'+{option}' if option else ''
    with open(f'{root}/init', 'w') as init:
        init.write(INIT)
    os.chmod(f'{root}/init', 0o755)
    initrd = f'{folder}/initrd.img'
    subprocess.run(f'cd {root} && find . | cpio -o -H newc --quiet | gzip -1 >{initrd}', shell=True, check=True)
    return kernel, initrd, orders


def picture(data):
    """A PPM's size and pixels."""
    head = re.match(rb'P6\s+(\d+)\s+(\d+)\s+255\s', data)
    return int(head[1]), int(head[2]), data[head.end():]


class Machine:
    def __init__(self, name, folder, kernel, initrd, orders):
        self.name, self.failed, self.lag = name, [], None
        self.kind = kind = MACHINES[name]
        self.folder = f'{folder}/{re.sub("[^a-z0-9]+", "-", name)}'
        os.makedirs(self.folder)
        modules = [module for driver in kind.drivers for module in orders[driver]]
        loads = f'modules={",".join(modules)}' if modules else ''
        accelerated = ['-accel', 'kvm', '-cpu', 'host'] if os.access('/dev/kvm', os.W_OK) else ['-accel', 'tcg']
        command = [
            'qemu-system-x86_64', '-machine', 'q35', '-m', '512', *accelerated, '-display', 'none', '-vga', 'none',
            '-nodefaults', '-serial', 'stdio', '-qmp', f'unix:{self.folder}/qmp,server,nowait', '-no-reboot',
            '-kernel', kernel, '-initrd', initrd,
            # With no cursor on the console, which blinks, a still display is still.
            '-append', f'console=ttyS0 console=tty0 quiet panic=-1 vt.global_cursor_default=0 {loads}'
            + (' fbcon=rotate:1' if kind.turned else ''),
        ]
        for card in kind.cards:
            command += ['-device', card]
        if kind.uefi:
            command += ['-bios', '/usr/share/ovmf/OVMF.fd']
        self.said = open(f'{self.folder}/said.log', 'w')
        self.machine = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.over = threading.Timer(SECONDS, self.machine.kill)
        self.over.start()

    def until(self, wanted):
        """What the machine says until a line that starts with `wanted`, that line included."""
        heard = []
        for line in self.machine.stdout:
            line = line.decode(errors='replace').strip()
            self.said.write(line[:300] + '\n')
            self.said.flush()
            heard.append(line)
            # The firmware's own lines have no end, so the first of ours can be behind them.
            if line.startswith(wanted) or line.endswith(wanted):
                return heard
        raise RuntimeError(f'it never said {wanted}')

    def ask(self, line, wanted=None):
        self.machine.stdin.write(f'{line}\n'.encode())
        self.machine.stdin.flush()
        return self.until(wanted or f'DONE {line.split()[0]}')

    def check(self, holds, what):
        if not holds:
            self.failed.append(what)

    def monitor(self, name):
        """What each card's monitor shows, as QEMU says."""
        shown = []
        with socket.socket(socket.AF_UNIX) as connection:
            connection.connect(f'{self.folder}/qmp')
            lines = connection.makefile('rw')

            def say(command, **arguments):
                lines.write(json.dumps({'execute': command, 'arguments': arguments}) + '\n')
                lines.flush()
                while True:
                    answer = json.loads(lines.readline())
                    if 'return' in answer or 'error' in answer:
                        return answer

            lines.readline()
            say('qmp_capabilities')
            for index, card in enumerate(self.kind.cards):
                path = f'{self.folder}/{name}-monitor-{index}.ppm'
                device = {'device': card.split('id=')[1]} if 'id=' in card else {}
                answer = say('screendump', filename=path, **device)
                if 'error' in answer:
                    raise RuntimeError(answer['error']['desc'])
                with open(path, 'rb') as file:
                    shown.append(picture(file.read()))
        return shown

    def see(self, name, displays=None):
        """Checks what the viewer sees against each monitor, and what it is told of the rest."""
        displays = self.kind.displays if displays is None else displays
        # An emulated machine can take seconds to catch up. A picture that is wrong stays so.
        for _ in range(4):
            told = [line for line in self.ask(f'see /tmp/{name}') if line.startswith('display')]
            monitors = self.monitor(name)
            seen = self.pictures(name)
            # Two cards' monitors can show the same, so each picture is matched to one that is left.
            left, wrong = list(monitors), 0
            for one in seen:
                if one in left:
                    left.remove(one)
                else:
                    wrong += 1
            if not wrong and len(seen) == displays:
                break
        hidden = [line for line in told if 'no driver on this computer works' in line]
        self.check(len(hidden) == self.kind.hidden, f'{name}: it was told of {told}')
        self.check(not wrong, f'{name}: {wrong} pictures are of no monitor')
        self.check(len(seen) == displays, f'{name}: {len(seen)} pictures, for {displays} displays')
        return monitors

    def pictures(self, name):
        """The pictures the viewer was last given."""
        seen = []
        for line in self.ask('files'):
            if line.startswith(f'FILE /tmp/{name}-'):
                path, data = line.split()[1:]
                path = f'{self.folder}/{os.path.basename(path)}'
                with open(path, 'wb') as file:
                    file.write(subprocess.run('base64 -d | gzip -d', shell=True, check=True, input=data.encode(),
                                              capture_output=True).stdout)
                with open(path, 'rb') as file:
                    seen.append(picture(file.read()))
        return seen

    def type(self, text, arrives=None):
        """Types a line, and checks what the console's reader is given."""
        heard = self.ask(f'text {text}', ('TYPED', 'DONE text'))
        # What the console was given, and the bench's own word that it is done, come in either order.
        heard += self.until('DONE text' if heard[-1].startswith('TYPED') else 'TYPED')
        typed = next(line for line in heard if line.startswith('TYPED'))
        self.check(typed == f'TYPED {arrives or text}', f'{text!r} arrived as {typed!r}')

    def use(self, lit):
        """Checks what a keyboard and a pointer do."""
        self.ask('events', 'LISTENING')
        self.type('Hello, world! {[~$]}')
        # Text comes out as it is while Control is held, and with Caps Lock on.
        self.ask('press 224')
        self.type('cd /Mnt')
        self.ask('release 224')
        self.ask('tap 57')
        self.type('Caps LOCK')
        self.ask('tap 57')
        # A layout that switches to another could make it something else.
        self.ask('lock')
        self.check('NOT DONE' in ' '.join(self.ask('text switched')), 'text was typed by a layout that switches')
        self.ask('unlock')
        # A key that is held types once: the viewer sends each repeat.
        self.ask('press 4')
        time.sleep(1)
        self.ask('release 4')
        self.type('.', arrives='a.')
        self.ask('press 4')
        self.type('banana', arrives='abanana')
        self.ask('release 4')
        # Text that can't all be typed isn't typed at all.
        told = ' '.join(self.ask('text rm /é/old'))
        self.check('NOT DONE' in told and 'é' in told, f'it was told {told!r} of text with no key for é')
        self.type('nothing before this')
        display = self.first()
        self.select(display)
        # A program that has taken the console over is given a pointer instead.
        heard = open(self.said.name).read()
        self.check('BTN_LEFT' not in heard, 'a pointer was pressed as well as what is on the console')
        self.ask('graphics')
        def heard(*asks):
            # What the pointer did is said by a program of its own, which can take a moment longer.
            return ' '.join(line for ask in (*asks, 'rest') for line in self.ask(ask))
        on, off = heard(f'click {display} 0 0'), heard(f'click {display} 9999 0')
        # With two displays, where they lie isn't known, and a click could land on the other.
        clicks = 1 if lit == 1 else 0
        self.check((on + off).count('BTN_LEFT, 1') == clicks, 'a click was made that should not be, or not made')
        self.check('NOT DONE' in off, 'a click past the edge was said to be made')
        self.check(('NOT DONE' in on) == (clicks == 0), 'what became of a click was not said')
        # The person there may have moved the pointer since, so a click in the same place puts it there again.
        heard(f'click {display} 100 100')
        placed = heard(f'click {display} 100 100').split('BTN_LEFT, 1')[0]
        self.check(not clicks or 'ABS_X' in placed and 'ABS_Y' in placed, 'a second click was made wherever it was')
        # Pressed there and let go of once the console is back, it doesn't stay down.
        both = heard(f'down {display} 100 100', 'console', f'up {display} 100 100')
        self.check(not clicks or both.rfind('BTN_LEFT, 0') > both.rfind('BTN_LEFT, 1'), 'a button was left down')

    def select(self, display):
        """Checks that text on the console is selected where it is, and pasted."""
        wide = self.size()[0]

        def middle(row, column, beside=0):
            across, down = column * 8 - 4 + beside, row * 16 - 8
            return f'{wide - 1 - down} {across}' if self.kind.turned else f'{across} {down}'

        def pastes(text):
            self.ask(f'paste {display} 0 0')
            self.type('', arrives=text)
        self.ask('words')
        for row, first, last, text in ((10, 17, 21, 'bravo'), (25, 61, 65, 'delta'), (10, 15, 11, 'alpha')):
            self.ask(f'drag {display} {middle(row, first)} {middle(row, last)}')
            pastes(text)
        # Clicked twice, it is the word, though the hand moves a little. A click elsewhere leaves it selected.
        self.ask(f'click {display} {middle(10, 25)}')
        for what, beside in (('down', 0), ('move', 1), ('up', 1)):
            self.ask(f'{what} {display} {middle(10, 25, beside)}')
        for what, beside in (('down', 0), ('move', 1), ('up', 1)):
            self.ask(f'{what} {display} {middle(20, 5, beside)}')
        pastes('charlie')
        # What is selected follows the pointer before the button is let go, and not after, even where a program took
        # the console over meanwhile.
        self.ask(f'down {display} {middle(10, 17)}')
        self.ask(f'move {display} {middle(10, 21)}')
        pastes('bravo')
        self.ask('graphics')
        self.ask(f'up {display} {middle(10, 21)}')
        self.ask('console')
        self.ask(f'move {display} {middle(10, 12)}')
        pastes('bravo')
        self.check('NOT DONE' in ' '.join(self.ask(f'click {display} 9999 0')), 'a click past the edge was made')
        # A program that asks is told of the button and where, as terminals tell it.
        self.ask('told')
        self.ask(f'click {display} {middle(10, 17)}')
        self.type('', arrives='\x1b[M 1*\x1b[M#1*')
        self.ask('untold')
        # A program that doesn't read can't take what is pasted, and holds nothing else up.
        self.ask('fill')
        self.ask(f'drag {display} {middle(1, 1)} {middle(29, 79)}')
        self.ask('deaf')
        began = time.monotonic()
        told = [' '.join(self.ask(f'paste {display} 0 0')) for _ in range(4)]
        self.check("isn't reading" in told[-1], f'it was told {told[-1]!r} of what no program read')
        self.check(time.monotonic() - began < 15, 'a program that did not read held it up')
        # Nor does it where another program's paste waits before ours, which can't be ended then.
        self.ask('pasting')
        began = time.monotonic()
        self.ask(f'paste {display} 0 0')
        told = ' '.join(self.ask(f'paste {display} 0 0'))
        self.check('pasted before' in told, f'it was told {told!r} of a paste behind another')
        self.check(time.monotonic() - began < 15, 'a paste behind another held it up')
        self.ask('heard')
        # It reads what there is first: a console that is full takes no keys.
        patience = time.monotonic() + 60
        typed = False
        while not typed and time.monotonic() < patience:
            said = self.ask('text enough', 'DONE text') + self.ask('rest')
            typed = any(line.startswith('TYPED') and 'enough' in line for line in said)
        self.check(typed, 'nothing could be typed after that')
        self.ask('words')

    def size(self):
        """How large the first display is."""
        with open(self.said.name) as said:
            line = next(line for line in said if line.startswith('display') and 'Ok(' in line)
        return [int(n) for n in re.search(r'Ok\(\((\d+), (\d+)\)\)', line).groups()]

    def first(self):
        """The first display it was told of that can be seen."""
        with open(self.said.name) as said:
            return next(line.split('"')[1] for line in said if line.startswith('display') and 'Ok(' in line)

    def run(self):
        try:
            self.until('READY')
            lit = self.kind.displays - self.kind.dark
            self.see('console', lit)
            if self.kind.displays:
                said = self.ask(f'lag {self.first()}')
                self.lag = next(line[4:] for line in said if line.startswith('LAG'))
                # The kernel tells of what another program writes. It would else be seen only once in a while.
                typed, written = (int(ms) for ms in re.findall(r'(\d+) ms', self.lag))
                self.check(written < typed + 100, f'what another program wrote was shown late: {self.lag}')
                self.ask('text ', 'DONE text')
                self.use(lit)
                self.ask('scroll')
                typed = self.see('scrolled', lit)
            if self.kind.old:
                # Some consoles scroll by moving where what is shown starts in the device's memory.
                panned = self.ask('pan')
                self.check('PAN 0,100' in panned, f'its driver did not move what it shows: {panned}')
                self.see('panned')
            if self.kind.displays and not self.kind.old:
                # The same pictures go on as a program takes the displays over, and as it ends.
                self.ask(f'desktop {self.kind.draws}'.strip(), 'DESKTOP')
                self.see('desktop')
                # The kernel puts the console back, as it would if a desktop failed.
                self.ask('end' if self.kind.slow else 'fail')
                patience = time.monotonic() + 20
                while self.monitor('after')[0] != typed[0] and time.monotonic() < patience:
                    time.sleep(0.5)
                self.check(self.see('after')[0] == typed[0], 'the console did not come back')
                display = self.first()
                self.ask(f'unplug {display}')
                ended = self.ask(f'gone {display}', 'ENDED')[-1]
                self.check(ended == 'ENDED Some(Gone)', f'unplugged, its picture did not end: {ended}')
                self.see('unplugged', self.kind.displays - 1)
            self.ask('stop')
        except Exception as error:
            self.check(False, f'{type(error).__name__}: {error}')
        finally:
            self.machine.kill()
            self.over.cancel()


def run(name, folder, built):
    machine = Machine(name, folder, *built)
    machine.run()
    with open(machine.said.name) as said:
        machine.last = [line.strip()[:120] for line in said][-60:]
    return machine


def main():
    parser = argparse.ArgumentParser(description=__doc__.split('\n\n')[0])
    parser.add_argument('--keep', help='keeps the pictures and what each machine said here')
    parser.add_argument('machines', nargs='*', metavar='machine', help='all of them, unless some are named')
    asked = parser.parse_args()
    unknown = [name for name in asked.machines if name not in MACHINES]
    if unknown:
        parser.error(f'no machine is named {unknown[0]!r}: {", ".join(MACHINES)}')
    with tempfile.TemporaryDirectory() as temporary:
        folder = os.path.abspath(asked.keep) if asked.keep else temporary
        os.makedirs(folder, exist_ok=True)
        built = image(temporary)
        began = time.monotonic()
        # More at once than there are processors would keep each other waiting.
        with concurrent.futures.ThreadPoolExecutor(os.cpu_count()) as pool:
            machines = list(pool.map(lambda name: run(name, folder, built), asked.machines or MACHINES))
    for machine in machines:
        lag = f': {machine.lag}' if machine.lag else ''
        print(f'{"FAILED" if machine.failed else "ok":7}{machine.name}{lag}')
        for what in machine.failed:
            print(f'       {what}')
        if machine.failed:
            print('       It last said:', *machine.last, sep='\n         ')
    print(f'in {time.monotonic() - began:.0f} seconds')
    sys.exit(any(machine.failed for machine in machines))


if __name__ == '__main__':
    main()
