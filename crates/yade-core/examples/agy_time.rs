// 真实会话对照：只读最后一轮 = 整份读；第二次不用再读
use std::time::Instant;
fn main() {
    let (mut n, mut bad) = (0, 0);
    let mut t = [0f64; 4];
    for p in std::env::args().skip(1).map(std::path::PathBuf::from) {
        let ms = |i: Instant| i.elapsed().as_secs_f64() * 1e3;
        let i = Instant::now(); let all = yade_core::agy_log::turn_from_all(&p); t[0] += ms(i);
        let i = Instant::now(); let a = yade_core::agy_log::steps_since_prompt(&p); t[1] += ms(i);
        let i = Instant::now(); yade_core::agy_log::last_at(&p); t[2] += ms(i);
        let i = Instant::now(); let b = yade_core::agy_log::steps_since_prompt(&p); yade_core::agy_log::last_at(&p); t[3] += ms(i);
        n += 1;
        let f = |x: &yade_core::model::Turn| format!("{:?} {:?} {}", x.started, x.ended, serde_json::to_string(&x.steps).unwrap());
        if f(&all) != f(&a) || f(&a) != f(&b) { bad += 1; println!("不一样 {}", p.display()); }
    }
    for _ in 0..2 { let i = Instant::now(); let r = yade_core::agy_log::find("yade-example-no-such-task", "/", 1_797_517_586_000, "对不上任何标题的任务"); println!("找一个对不上的任务 {:?} {:?}", i.elapsed(), r.is_some()); }
    println!("{n} 个会话，不一样 {bad}；整份 {:.0} ms，最后一轮 {:.0} ms，最后时间 {:.1} ms，没变时两样一起 {:.1} ms", t[0], t[1], t[2], t[3]);
}
