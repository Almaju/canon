import sys,re
src=open(sys.argv[1]).read(); out=[]
have=set(re.findall(r'^(\w+)(?:<[^=]*>)? = ',src,re.M))
arrows=set(re.sub(r'\s+',' ',a) for a in re.findall(r'^(.+ => \w+(?:<\w+>)?) \{',src,re.M))
for l in open('/tmp/std/std.can'):
    l=l.rstrip()
    m=re.match(r'(\w+)(?:<\w+>)? = ',l)
    if m and m.group(1) in have: continue
    m=re.match(r'(.+ => \w+) \{',l)
    if m and m.group(1) in arrows: continue
    out.append(l)
open(sys.argv[2],'w').write(src+'\n'+re.sub(r'\n\n+','\n\n','\n\n'.join(out))+'\n')
