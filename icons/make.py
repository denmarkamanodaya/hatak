# Draws the app icon: a square-cut ink arrow pulled down onto a line, on the portfolio's off-white.
# Needs Pillow. macOS rounds app icons, so that one is drawn rounded; the Chrome ones are square.
from PIL import Image, ImageDraw
S = 1024; PAPER = (246, 245, 241, 255); INK = (10, 10, 10, 255)
def draw(pad, radius, zoom):
    k = 2; im = Image.new("RGBA", (S*k, S*k), (0, 0, 0, 0)); d = ImageDraw.Draw(im)
    d.rounded_rectangle([pad*k, pad*k, (S-pad)*k, (S-pad)*k], radius=radius*k, fill=PAPER)
    at = lambda *v: [(S/2 + (n-512)*zoom)*k for n in v]
    d.rectangle(at(456, 262, 568, 500), fill=INK)
    d.polygon([tuple(at(*p)) for p in [(330, 470), (694, 470), (512, 660)]], fill=INK)
    d.rectangle(at(318, 712, 706, 784), fill=INK)
    return im.resize((S, S), Image.LANCZOS)
draw(100, 185, 1).save("icon.png"); f = draw(0, 0, 1.45)
for n in (16, 48, 128): f.resize((n, n), Image.LANCZOS).save(f"../extension/icon{n}.png")
