"""Start kleene in a pseudo-terminal at several sizes and check the footer is on the last row and the header box is square.

Usage: python3 -I scripts/check_bottom.py target/release/kleene <project dir>   (needs the pyte package)
"""
import os, pty, select, sys, time, struct, fcntl, termios
import pyte, wcwidth

# The child changes to the project's directory before it starts the binary,
# so a relative path to the binary is made absolute here, from this one.
binary, cwd = os.path.abspath(sys.argv[1]), sys.argv[2]
for rows, cols in [(24, 80), (34, 100), (50, 132)]:
    screen = pyte.Screen(cols, rows); stream = pyte.ByteStream(screen)
    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(cwd); os.execv(binary, [binary])
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
    end = time.time() + 2.5
    while time.time() < end:
        r, _, _ = select.select([fd], [], [], 0.05)
        if r:
            d = os.read(fd, 65536)
            if b"\x1b[6n" in d: os.write(fd, f"\x1b[{screen.cursor.y+1};{screen.cursor.x+1}R".encode())
            if b"\x1b[?u" in d: os.write(fd, b"\x1b[?0u")
            if b"\x1b[c" in d: os.write(fd, b"\x1b[?62c")
            stream.feed(d)
    lines = [l.rstrip() for l in screen.display]
    last = lines[-1]
    box = [l for l in lines[:3]]
    widths = [wcwidth.wcswidth(l) for l in box]
    print(f"{rows}x{cols}: last row = {last.strip()[:40]!r}…{last[-16:]!r}; footer on last row: {'? for shortcuts' in last and 'effort medium' in last}; header widths {widths}")
    os.kill(pid, 9); os.waitpid(pid, 0)
