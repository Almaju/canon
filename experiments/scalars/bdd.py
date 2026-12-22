import sys,time
sys.setrecursionlimit(10**6)
class B:
    def __init__(s): s.u={}; s.n=[(1<<30,0,0),(1<<30,1,1)]; s.c={}
    def mk(s,v,l,h):
        if l==h: return l
        k=(v,l,h); r=s.u.get(k)
        if r is None: r=len(s.n); s.n.append(k); s.u[k]=r
        return r
    def ite(s,f,g,h):
        if f<2: return g if f else h
        if g==h: return g
        if g==1 and h==0: return f
        k=(f,g,h); r=s.c.get(k)
        if r is not None: return r
        N=s.n; v=min(N[f][0],N[g][0],N[h][0])
        c=lambda x,i:N[x][i] if N[x][0]==v else x
        r=s.mk(v,s.ite(c(f,1),c(g,1),c(h,1)),s.ite(c(f,2),c(g,2),c(h,2)))
        s.c[k]=r; return r
    def var(s,i): return s.mk(i,0,1)
    def A(s,a,b): return s.ite(a,b,0)
    def O(s,a,b): return s.ite(a,1,b)
    def X(s,a,b): return s.ite(a,s.ite(b,0,1),b)
def vs(b,n): return [b.var(2*i) for i in range(n)],[b.var(2*i+1) for i in range(n)]
# definition par moities (celle ecrite en Canon)
def half(b,c,x,y):
    if len(x)==1: return b.O(b.A(c,b.O(x[0],y[0])),b.A(x[0],y[0])),[b.X(c,b.X(x[0],y[0]))]
    h=len(x)//2; c1,l=half(b,c,x[:h],y[:h]); c2,r=half(b,c1,x[h:],y[h:]); return c2,l+r
# modele independant de i64.add : retenue anticipee (generate/propagate)
def spec(b,x,y):
    out=[];n=len(x);car=0
    for i in range(n):
        out.append(b.X(b.X(x[i],y[i]),car)); car=b.ite(x[i],b.O(y[i],car),b.A(y[i],car))
    return out
def neg(b,y): return [b.X(v,1) for v in y]
for n in (8,64):
    b=B(); x,y=vs(b,n); t=time.time(); ok=half(b,0,x,y)[1]==spec(b,x,y); print(f"add {n} bits: prouve={ok} noeuds={len(b.n)} {1000*(time.time()-t):.1f} ms")
    b=B(); x,y=vs(b,n); t=time.time(); f=half(b,0,x,y)[1]; f[n//2]=b.O(f[n//2],b.A(x[0],y[n-1])); print(f"  definition fausse d'un bit: prouve={f==spec(b,x,y)}")
    b=B(); x,y=vs(b,n); t=time.time()
    lt=0
    for i in range(n): lt=b.ite(b.X(x[i],y[i]),y[i] if i<n-1 else x[i],lt)
    c,d=half(b,1,x,neg(b,y)); ov=b.A(b.X(x[-1],y[-1]),b.X(d[-1],x[-1])); print(f"lt_s {n} bits: prouve={lt==b.X(d[-1],ov)} {1000*(time.time()-t):.1f} ms")
def mul(b,x,y,rev):
    n=len(x); acc=[0]*n
    for i in (range(n-1,-1,-1) if rev else range(n)):
        acc=half(b,0,acc,[0]*i+[b.A(y[i],x[k]) for k in range(n-i)])[1] if n&(n-1)==0 else add(b,acc,[0]*i+[b.A(y[i],x[k]) for k in range(n-i)])
    return acc
def add(b,x,y): return spec(b,x,y)
T=time.time()
for n in range(4,15):
    b=B(); x,y=vs(b,n); t=time.time(); ok=mul(b,x,y,0)==mul(b,x,y,1); d=time.time()-t; print(f"mul {n} bits: prouve={ok} noeuds={len(b.n)} {d:.2f} s",flush=True)
    if d>12: break
