// Node 20+. A report and the original fixture directory are optional together.
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { createHash } from 'node:crypto';
const html = readFileSync(new URL('../../docs/demo/index.html', import.meta.url), 'utf8');
const js = html.split('<script>')[1].split('</script>')[0];
new Function(js);
const start = js.indexOf('const sample='), end = js.indexOf('function counts');
assert(start > 0 && end > start);
const {sample, classify} = new Function(js.slice(start,end)+';return {sample,classify}')();
const model = sample();
assert.equal(model.length,1000);
assert.deepEqual(classify([['猫.txt','a'],['m','b'],['edit','c'],['gone','d'],['copy','b']],
    [['猫.txt','a'],['new','b'],['edit','x'],['copy-of-edit','c']]),
    [['猫.txt',0,'猫.txt'],['m',1,'new'],['edit',2,'edit'],['gone',3,null],['copy',1,'new']]);
assert.deepEqual(classify([['A','a']],[['a','a']]),[['A',1,'a']]);
assert.deepEqual(classify([['x','a']],[]),[['x',3,null]]);
assert.deepEqual(classify([],[]),[]);
assert.deepEqual([0,1,2,3].map(k=>model.filter(x=>x[1]===k).length),[600,380,10,10]);
if(process.argv[2]){
 const dir=process.argv[2];
 const hashes = name => readdirSync(join(dir,name),{recursive:true,withFileTypes:true})
   .filter(entry=>entry.isFile()).map(entry=>{
     const parent = entry.parentPath ?? entry.path;
     const file=join(parent,entry.name);
     return [file.slice(join(dir,name).length+1).replaceAll('\\','/'),createHash('sha256').update(readFileSync(file)).digest('hex')];
   }).sort(([a],[b])=>a.localeCompare(b));
 const left=hashes('old'),right=hashes('backup');
 assert.equal(right.length,1000);
 assert.deepEqual(classify(left,right),model);
 if(process.argv[3]){
  const report=JSON.parse(readFileSync(process.argv[3],'utf8'));
  const keys=['same_path','relocated','different','missing'];
  const rows=report.entries.map(r=>[r.path.slice(1),keys.indexOf(r.category),r.target?.slice(1)??null]);
  assert.deepEqual(rows.sort(([a],[b])=>a.localeCompare(b)),model);
  console.log('1,000 CLI rows agree with both browser classifications and the embedded sample.');
 }
}
console.log('Folder demo tests passed.');
