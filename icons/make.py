# Draws the app icon: a rope-like arrow pulled down into a tray.
from PIL import Image, ImageDraw
S=1024
def draw(pad):
    im=Image.new("RGBA",(S*2,S*2),(0,0,0,0)); d=ImageDraw.Draw(im); k=2
    d.rounded_rectangle([pad*k,pad*k,(S-pad)*k,(S-pad)*k],radius=int((S-2*pad)*.225)*k,fill=(16,58,52,255))
    c=S; w=(S-2*pad)/824
    y=lambda v:(S/2+(v-512)*w)*k; x=lambda v:(S/2+(v-512)*w)*k
    cols=[(255,205,92,255),(255,176,59,255),(255,205,92,255)]
    for i,(a,b) in enumerate([(250,342),(362,454),(474,566)]):
        d.rounded_rectangle([x(462),y(a),x(562),y(b)],radius=22*w*k,fill=cols[i])
    d.polygon([(x(372),y(566)),(x(652),y(566)),(x(512),y(712))],fill=(255,176,59,255))
    for r in [(296,640,356,790),(668,640,728,790),(296,730,728,790)]:
        d.rounded_rectangle([x(r[0]),y(r[1]),x(r[2]),y(r[3])],radius=24*w*k,fill=(233,244,239,255))
    return im.resize((S,S),Image.LANCZOS)
draw(100).save("icon.png"); f=draw(20)
for n in (16,48,128): f.resize((n,n),Image.LANCZOS).save(f"../extension/icon{n}.png")
