# flat icon with the same face, for 64 px and below, and for the website bar
def face(p=1.0,tiny=False):
    O=[]
    a=lambda d,f:O.append(f'<path d="{d}" fill="{f}"/>')
    a("M330,196 C400,150 470,150 512,170 V360 C450,350 400,330 360,330Z","#262b42")                      # neck
    if not tiny:a("M452,148 C480,140 500,140 512,144 V396 C480,384 452,340 446,290 C440,230 440,180 452,148Z","#3f70f2");O.append(''.join(f'<circle cx="{x}" cy="{y}" r="11" fill="#ffe9bd"/>' for x,y in((478,190),(472,250),(484,308),(506,226),(508,350))))
    a("M250,96 C350,80 432,150 432,256 C432,352 366,424 268,424 C190,424 130,384 116,320 C96,200 150,110 250,96Z","#262b42")   # head
    a("M424,246 C446,316 396,416 300,422 C296,360 330,250 380,232 C402,226 418,230 424,246Z","#fff4e0")   # cheek
    a("M20,318 C10,296 26,276 56,268 C110,250 140,218 196,214 C262,210 306,250 316,300 C318,316 306,324 288,326 C210,330 150,372 84,372 C46,372 28,346 20,318Z","#6b75a3") # beak
    a("M26,330 C60,344 150,336 296,325 C230,334 160,376 84,376 C50,376 34,354 26,330Z","#454d74")
    if not tiny:
        O.append('<ellipse cx="120" cy="270" rx="24" ry="11" transform="rotate(-14 120 270)" fill="#14121f"/>')
        a("M118,196 C118,150 140,122 170,128 L176,206 C150,216 134,222 122,232Z","#fffaf0");O.append('<ellipse cx="140" cy="200" rx="15" ry="22" fill="#14121f"/>')
    a("M196,168 L372,96 C402,150 384,254 304,256 C244,256 204,222 196,168Z","#fffaf0")                    # eye
    O.append(f'<circle cx="288" cy="188" r="{44 if tiny else 40}" fill="#14121f"/>')
    if not tiny:O.append('<circle cx="298" cy="162" r="11" fill="#fffaf0"/>')
    a("M160,178 C156,150 176,134 206,122 L352,58 C378,50 396,70 392,98 C388,112 380,116 366,120 L206,190 C182,198 164,194 160,178Z","#59628a" if not tiny else "#7d88b5") # brow
    if not tiny:a("M106,186 C96,150 116,112 146,104 C172,100 182,124 178,152 C176,180 154,200 130,204 C116,204 110,198 106,186Z","#59628a")
    return ''.join(O)
BG='<defs><linearGradient id="q" x2="0" y2="1"><stop stop-color="#ffcd78"/><stop offset="1" stop-color="#ff963c"/></linearGradient><clipPath id="r"><rect width="512" height="512" rx="116"/></clipPath></defs>'
def svg(tiny):
    t='translate(14,8) scale(.98)' if not tiny else 'translate(-18,-14) scale(1.06)'
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512"><title>HonkDB</title>{BG}<g clip-path="url(#r)"><rect width="512" height="512" fill="url(#q)"/><g transform="{t}">{face(tiny=tiny)}</g></g></svg>'
def mark():return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512"><title>HonkDB</title>{face(tiny=True)}</svg>'
if __name__=='__main__':
    open('app-icon-small.svg','w').write(svg(False));open('app-icon-tiny.svg','w').write(svg(True))
