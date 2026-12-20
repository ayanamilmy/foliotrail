#![forbid(unsafe_code)]
use core_ops::{
    consolidate::{self, Inventory, Plan},
    UndoJournal,
};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Write},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
fn save(path: &str, value: &impl serde::Serialize) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(value)?;
    let mut file = File::create_new(path)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    writeln!(io::stdout(), "sha256 {:x}", Sha256::digest(&bytes))?;
    Ok(())
}
fn load<T: serde::de::DeserializeOwned>(path: &str) -> Result<T> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}
#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let Some((cmd, rest)) = args.split_first() else {
        return Err("use index, find, audit, plan, apply or verify".into());
    };
    match (cmd.as_str(),rest){
        ("index",[output,root])=>save(output,&consolidate::index(root)?)?,
        ("refresh",[output,old,root])=>{
            let next=load::<Inventory>(old)?.refresh_at(root)?;
            writeln!(io::stdout(),"{} NTFS change numbers",next.change_numbers())?;
            save(output,&next)?;
        },
        ("find",[term,files @ ..]) if !files.is_empty()=>{
            let q=term.to_lowercase();
            for f in files{
                let inv:Inventory=load(f)?;
                for name in inv.names().filter(|n|n.to_lowercase().contains(&q)){writeln!(io::stdout(),"{}{}",inv.root,name)?;}
            }
        },
        ("audit",[a,b])=>{
            let report=load::<Inventory>(a)?.audit(&load(b)?)?;
            serde_json::to_writer_pretty(io::stdout(),&report)?;
            if report.values().any(|s|!s.starts_with("verified:")){return Err("unverified items".into())}
        },
        ("compare",[source,target])=>{
            let report=consolidate::compare(source,target)?;
            serde_json::to_writer_pretty(io::stdout(),&report)?;
            writeln!(io::stdout())?;
        },
        ("plan",[file,target,roots @ ..])=>{
            let plan=consolidate::plan(target,roots)?;
            let free=plan.available().await?;
            writeln!(io::stdout(),"{} entries, {} bytes, {} free, conflicts {:?}",plan.outputs.len(),plan.bytes,free,plan.conflicts)?;
            save(file,&plan)?;
        },
        ("apply",[file,hash,prior @ ..]) if prior.len()<=1=>{
            let bytes=fs::read(file)?;
            if format!("{:x}",Sha256::digest(&bytes))!=*hash{return Err("review plan and confirm its SHA-256".into())}
            let plan:Plan=serde_json::from_slice(&bytes)?;
            let mut last=0;
            let reused=UndoJournal::local().merge(&plan,prior.first().map(String::as_str),|stage,n|{
                if n==0||n-last>=16*1024*1024{
                    writeln!(io::stderr(),"checkpoint {stage} {n}/{}",plan.bytes)?;
                    last=n;
                }
                Ok(())
            }).await?;

            writeln!(io::stdout(),"verified, {reused} prefix bytes reused")?;
        },
        ("verify",[file])=>{load::<Plan>(file)?.verify()?;writeln!(io::stdout(),"verified")?;}
        _=>return Err("index OUT ROOT | refresh OUT OLD ROOT | find TERM INDEX... | audit OLD BACKUP | compare SOURCE TARGET | plan OUT NEW_DIR SOURCE... | apply PLAN SHA256 [CHECKPOINT] | verify PLAN".into())
    }
    Ok(())
}
