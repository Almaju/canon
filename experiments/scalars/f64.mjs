const leb=n=>{const o=[];do{let b=n&127;n>>>=7;o.push(n?b|128:b)}while(n);return o};
const sec=(id,c)=>[id,...leb(c.length),...c]; const f8=x=>[...new Uint8Array(new Float64Array([x]).buffer)];
function mod(asBits){const V=asBits?0x7e:0x7c, get=[0x20,1,...(asBits?[0xbf]:[])], set=[...(asBits?[0xbd]:[]),0x21,1];
 const c1=x=>[0x44,...f8(x)], k=x=>asBits?[...c1(x),0xbd,0xbf]:c1(x);
 const body=[2,1,V,1,0x7e,/*locals:1 acc,2 dummy*/ ...c1(1),...set, 0x03,0x40, ...get,...k(1.0000001),0xa2,...k(0.25),0xa0,...set, 0x20,0,0x42,1,0x7d,0x22,0,0x50,0x45,0x0d,0,0x0b, ...get,0x0b];
 return new WebAssembly.Module(new Uint8Array([0,97,115,109,1,0,0,0,...sec(1,[1,0x60,1,0x7e,1,0x7c]),...sec(3,[1,0]),...sec(7,[1,1,102,0,0]),...sec(10,[1,...leb(body.length),...body])]))}
for(const b of [false,true,false,true]){const f=new WebAssembly.Instance(mod(b)).exports.f; f(1000000n); let t=performance.now(); const r=f(300000000n); console.log(b?'Bit^64 (i64 + reinterpret)':'f64 natif',Math.round(performance.now()-t),'ms',r)}
