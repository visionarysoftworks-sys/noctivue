use std::io::Write;
fn main(){
  let mut o=std::io::BufWriter::new(std::fs::File::create("floats.txt").unwrap());
  let mut v:Vec<u64>=vec![0,1<<63,0x7ff0000000000000,0xfff0000000000000,0x7ff8000000000000,1,0x000fffffffffffff,0x0010000000000000,0x7fefffffffffffff];
  for e in 0..2047u64{ for d in [0u64,1,2]{ v.push((e<<52)+d); if e>0{v.push((e<<52)-1-d);} } }
  for p in -323..=308{ let x:f64=format!("1e{p}").parse().unwrap(); for d in 0..3{ v.push(x.to_bits()+d); v.push(x.to_bits().saturating_sub(d)); } }
  for i in -2000i64..2000{ v.push((i as f64).to_bits()); v.push((i as f64/1000.0).to_bits()); }
  let mut s=0x9E3779B97F4A7C15u64;
  let mut r=||{s^=s<<13;s^=s>>7;s^=s<<17;s};
  for _ in 0..200000{v.push(r());}
  for _ in 0..60000{ let x=(r()%100_000_000) as f64/ (10f64.powi((r()%12) as i32)); v.push(x.to_bits()); }
  for b in &v{ writeln!(o,"{:016x} {}",b,f64::from_bits(*b)).unwrap(); }
  println!("{}",v.len());
}
