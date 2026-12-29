#!/usr/bin/env python3
# SPDX-License-Identifier: BUSL-1.1
"""Shows virtual machines with no desktop, and checks what the viewer sees against what each machine's own
monitor shows, as QEMU says, and what it types against what arrives.

    bench/linux.py [--keep <folder>] [<machine>...]

Each machine has a different graphics card, and boots Ubuntu's kernel. They run side by side, without KVM where
there is none. Needs, on Ubuntu 24.04: qemu-system-x86, ovmf, busybox-static, cpio, zstd, musl-tools,
linux-image-generic, and Rust's x86_64-unknown-linux-musl target. Reading the kernel needs root.
"""
import argparse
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
DRIVERS = ['bochs', 'virtio-gpu', 'cirrus']
SECONDS = 90

# Each machine: its graphics, whether its firmware is UEFI and its image has graphics drivers, how many displays
# the viewer is to be shown, and where in its memory the stand-in for a desktop draws.
MACHINES = {
    'bochs': (['VGA'], False, True, 1, ''),
    'virtio, from the middle of its memory': (['virtio-vga'], False, True, 1, '64 32'),
    'cirrus, in 16 bits': (['cirrus-vga'], False, True, 1, ''),
    'two cards': (['VGA', 'bochs-display,id=second'], False, True, 2, ''),
    'uefi, no driver for its card': (['VGA'], True, False, 1, ''),
    'no uefi, no driver': (['VGA'], False, False, 0, ''),
    'no graphics': ([], False, True, None, ''),
}

INIT = r'''#!/bin/busybox sh
/bin/busybox --install -s /bin; export PATH=/bin
mount -t proc p /proc; mount -t sysfs s /sys; mount -t devtmpfs d /dev
exec >/dev/ttyS0 2>&1 </dev/ttyS0; stty raw -echo
dmesg -n 1
for module in $(sed 's/.*modules=\([^ ]*\).*/\1/; s/,/ /g; /=/d' /proc/cmdline); do insmod /lib/modules/$module.ko; done
sleep 1; chvt 1
printf '\033[2J\033[H\033[31mred \033[32mgreen \033[34mblue\033[0m on the console\n' >/dev/tty1
(exec setsid sh -c 'while read -r line; do echo "TYPED $line" >/dev/ttyS0; done </dev/tty1') &
mkfifo /asked
while read -r line; do
  case $line in
    desktop*) bench $line & ;;
    events) bench events & ;;
    files) for file in /tmp/*.ppm; do [ -e "$file" ] && echo "FILE $file $(gzip -c "$file" | base64 | tr -d '\n')"; done; echo "DONE files" ;;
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
    order = []
    release = kernel.split('vmlinuz-')[1]
    for driver in DRIVERS:
        ask = ['modprobe', '-S', release, '--show-depends', driver]
        for line in subprocess.run(ask, check=True, capture_output=True, text=True).stdout.splitlines():
            how, path = line.split()[:2]
            name = os.path.basename(path).split('.')[0]
            if how == 'insmod' and name not in order:
                order.append(name)
                subprocess.run(['zstd', '-qd', path, '-o', f'{root}/lib/modules/{name}.ko'], check=True)
    with open(f'{root}/init', 'w') as init:
        init.write(INIT)
    os.chmod(f'{root}/init', 0o755)
    initrd = f'{folder}/initrd.img'
    subprocess.run(f'cd {root} && find . | cpio -o -H newc --quiet | gzip -1 >{initrd}', shell=True, check=True)
    return kernel, initrd, order


def picture(data):
    """A PPM's size and pixels."""
    head = re.match(rb'P6\s+(\d+)\s+(\d+)\s+255\s', data)
    return int(head[1]), int(head[2]), data[head.end():]


class Machine:
    def __init__(self, name, folder, kernel, initrd, modules):
        self.name, self.failed = name, []
        cards, uefi, drivers, self.displays, self.desktop = MACHINES[name]
        self.folder = f'{folder}/{re.sub("[^a-z0-9]+", "-", name)}'
        os.makedirs(self.folder)
        self.cards = cards
        loads = f'modules={",".join(modules)}' if drivers else ''
        accelerated = ['-accel', 'kvm', '-cpu', 'host'] if os.access('/dev/kvm', os.W_OK) else ['-accel', 'tcg']
        command = [
            'qemu-system-x86_64', '-machine', 'q35', '-m', '512', *accelerated, '-display', 'none', '-vga', 'none',
            '-nodefaults', '-serial', 'stdio', '-qmp', f'unix:{self.folder}/qmp,server,nowait', '-no-reboot',
            '-kernel', kernel, '-initrd', initrd,
            # With no cursor on the console, which blinks, a still display is still.
            '-append', f'console=ttyS0 console=tty0 quiet panic=-1 vt.global_cursor_default=0 {loads}',
        ]
        for card in cards:
            command += ['-device', card]
        if uefi:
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
            for index, card in enumerate(self.cards):
                path = f'{self.folder}/{name}-monitor-{index}.ppm'
                device = {'device': card.split('id=')[1]} if 'id=' in card else {}
                answer = say('screendump', filename=path, **device)
                if 'error' in answer:
                    raise RuntimeError(answer['error']['desc'])
                with open(path, 'rb') as file:
                    shown.append(picture(file.read()))
        return shown

    def see(self, name):
        """Checks what the viewer sees against each monitor."""
        self.ask(f'see /tmp/{name}')
        monitors = self.monitor(name)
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
        # Two cards' monitors can show the same, so each picture is matched to one that is left.
        left = list(monitors)
        for one in seen:
            if one in left:
                left.remove(one)
            else:
                self.check(False, f'{name}: a picture is of no monitor')
        self.check(len(seen) == self.displays, f'{name}: {len(seen)} pictures, for {self.displays} displays')

    def run(self):
        try:
            self.until('READY')
            if self.displays:
                self.see('console')
                self.ask('events', 'LISTENING')
                typed = self.ask('text Hello, world! {[~$]}', 'TYPED')
                self.check(typed[-1] == 'TYPED Hello, world! {[~$]}', f'typed {typed[-1]!r}')
                # A key that is held types once: the viewer sends each repeat.
                self.ask('hold 4')
                self.check(self.ask('text .', 'TYPED')[-1] == 'TYPED a.', 'a held key repeated')
                display = next(line.split('"')[1] for line in open(self.said.name) if line.startswith('display'))
                clicked = ' '.join(self.ask(f'click {display} 0 0'))
                clicked += ' '.join(self.ask(f'click {display} 9999 0'))
                self.check(clicked.count('BTN_LEFT, 1') == 1, 'a click off the display was made, or one on it was not')
                self.see('typed')
                self.ask(f'desktop {self.desktop}'.strip(), 'DESKTOP')
                self.see('desktop')
            else:
                shown = ' '.join(self.ask('see /tmp/none'))
                hidden = 'no driver on this computer works with its graphics card' in shown
                self.check(hidden == (self.displays == 0), f'it was told of {shown}')
            self.ask('stop')
        except Exception as error:
            self.check(False, f'{type(error).__name__}: {error}')
        finally:
            self.machine.kill()
            self.over.cancel()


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
        machines = [Machine(name, folder, *built) for name in asked.machines or MACHINES]
        began = time.monotonic()
        running = [threading.Thread(target=machine.run) for machine in machines]
        for one in running:
            one.start()
        for one in running:
            one.join()
    for machine in machines:
        print(f'{"FAILED" if machine.failed else "ok":7}{machine.name}')
        for what in machine.failed:
            print(f'       {what}')
    print(f'in {time.monotonic() - began:.0f} seconds')
    sys.exit(any(machine.failed for machine in machines))


if __name__ == '__main__':
    main()
