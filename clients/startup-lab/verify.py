"""Local-only end-to-end smoke tests, same 96-DPI setup as measure.py."""
import hashlib
import time
from bench import (
    BOOK, OUT, Capture, c, classname, launch, marks, owned, pin,
    post, shutdown, target_at, u, w, wait,
)
from measure import guard, home, see_report

def click_at(h, x, y):
    control = target_at(h, x, y)
    assert classname(control) == "Chrome_RenderWidgetHostHWND"
    p = w.POINT(x,y)
    u.ClientToScreen(h,c.byref(p))
    u.ScreenToClient(control,c.byref(p))
    for msg, flags in ((0x200,0),(0x201,1),(0x202,0)):
        post(control,msg,flags,p.x|(p.y<<16))

def verify(cap, mode):
    guard()
    proc, start = launch(mode, OUT/"verify", BOOK)
    try:
        h=wait(proc,lambda:owned(proc))
        pin(h)
        see_report(proc,h,cap,False)
        wait(proc,lambda: "review" in marks(h,start))
        def checked():
            # Solid background inside the first checkbox, independent of text.
            return int(cap.px[231:235,112:116,1].mean())
        wait(proc,lambda:cap.grab(h))
        green=checked()
        click_at(h,118,238)
        wait(proc,lambda:cap.grab(h) and abs(checked()-green)>45)
        click_at(h,118,238)
        wait(proc,lambda:cap.grab(h) and abs(checked()-green)<10)
        backdrop=int(cap.px[95,23,1])
        click_at(h,860,239)
        wait(proc,lambda:cap.grab(h) and abs(int(cap.px[95,23,1])-backdrop)>25)
        click_at(h,30,370)
        wait(proc,lambda:cap.grab(h) and abs(int(cap.px[95,23,1])-backdrop)<10)
        click_at(h,46,32)
        wait(proc,lambda:cap.grab(h) and home(cap.px,False))
        old=int(cap.px[116,40,1])
        click_at(h,930,32)
        wait(proc,lambda:cap.grab(h) and abs(int(cap.px[116,40,1])-old)>100)
        click_at(h,930,32)
        wait(proc,lambda:cap.grab(h) and abs(int(cap.px[116,40,1])-old)<10)
        print(mode,"real report, toggle x2, details, dismiss, home, theme x2 OK",flush=True)
    finally:
        shutdown(proc)
        time.sleep(.3)

def digest(path):
    with path.open('rb') as f:
        return hashlib.file_digest(f,"sha256").hexdigest()

if __name__=="__main__":
    original = digest(BOOK)
    cap=Capture()
    try:
        for mode in ["web","web-sw"]:
            verify(cap,mode)
    finally:
        cap.close()
        assert digest(BOOK)==original, "source changed"
