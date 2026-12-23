"""Small FTP server for tests: one user, passive mode, resume and a speed cap."""
import os, socket, sys, threading, time
ROOT = sys.argv[1]
def client(c):
    f = c.makefile("r", newline="\r\n"); say = lambda s: c.sendall((s + "\r\n").encode())
    user = ""; ok = False; at = 0; data = None; say("220 hi")
    for line in f:
        cmd, _, arg = line.strip().partition(" "); cmd = cmd.upper(); p = os.path.join(ROOT, arg.lstrip("/"))
        if cmd == "USER": user = arg; say("331 password")
        elif cmd == "PASS": ok = user == "me" and arg == 's"ecret'; say("230 ok" if ok else "530 no")
        elif cmd == "QUIT": say("221 bye"); return
        elif not ok: say("530 log in")
        elif cmd == "PWD": say('257 "/"')
        elif cmd in ("TYPE", "CWD"): say("200 ok")
        elif cmd == "EPSV": data = socket.create_server(("127.0.0.1", 0)); say("229 ok (|||%d|)" % data.getsockname()[1])
        elif cmd == "REST": at = int(arg); say("350 ok")
        elif cmd in ("SIZE", "MDTM", "RETR") and not os.path.isfile(p): say("550 missing")
        elif cmd == "SIZE": say("213 %d" % os.path.getsize(p))
        elif cmd == "MDTM": say("213 " + time.strftime("%Y%m%d%H%M%S", time.gmtime(os.path.getmtime(p))))
        elif cmd == "RETR":
            say("150 (%d bytes)" % (os.path.getsize(p) - at)); d, _ = data.accept()
            with d, open(p, "rb") as h:
                h.seek(at); at = 0
                while b := h.read(65536): d.sendall(b); time.sleep(0.03)
            say("226 done")
        else: say("502 no")
def run(c):
    try: client(c)
    except OSError: pass
    finally: c.close()
s = socket.create_server(("127.0.0.1", 0)); print(s.getsockname()[1], flush=True)
while True: threading.Thread(target=run, args=(s.accept()[0],), daemon=True).start()
