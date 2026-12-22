import fs from 'fs';
const [,,hex,src,out,reps]=process.argv;
const m=new WebAssembly.Module(Buffer.from(fs.readFileSync(hex,'utf8').trim(),'hex')); const s=fs.readFileSync(src);
let best=1e9,res;
for(let k=0;k<+reps;k++){const imp={};
for(const i of WebAssembly.Module.imports(m))(imp[i.module]??={})[i.name]=()=>{throw Error('imp')};
const x=new WebAssembly.Instance(m,imp).exports; x.memory.grow(65536-x.memory.buffer.byteLength/65536);
const at=(65536-64)*65536; new Uint8Array(x.memory.buffer,at,s.length).set(s);
const t=performance.now(); const [p,l]=x.output(at|0,s.length); best=Math.min(best,performance.now()-t);
res=Buffer.from(new Uint8Array(x.memory.buffer,p>>>0,l)).toString();}
fs.writeFileSync(out,res+'\n'); console.log(hex,'compile',src,Math.round(best)+' ms' ,res.length);
