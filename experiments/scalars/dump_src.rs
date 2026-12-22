fn main(){let p=std::env::args().nth(1).unwrap();let l=canon::loader::load_module(std::path::Path::new(&p)).expect("load");print!("{}",canon::checker::reachable_source(&l));}
