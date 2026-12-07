import assert from "node:assert/strict";
import {readFileSync} from "node:fs";
function runRegression(html, assert) {
  // Exercise the real embedded JS against a deterministic DOM double.
  // This checks timing and state transitions, not actual CEF pixels.
  const script=html.match(/<script>([\s\S]*?)<\/script>/)[1]
    .replace(/poll\(\);\s*if\(kind!=="cover"\)requestAnimationFrame\(updateClock\);\s*$/,"");
  function page(hash="",kind="lyrics"){
    let now=1000;
    const make=()=>{
      const css=new Map(),classes=new Set(),attrs=new Map();
      const el={hidden:false,children:[],dataset:{},clientHeight:180,clientWidth:1200,
        scrollHeight:40,scrollWidth:100,offsetHeight:40,textContent:"",
        style:{getPropertyValue:k=>css.get(k)||"",setProperty:(k,v)=>css.set(k,v),
          removeProperty:k=>css.delete(k)},
        classList:{toggle:(k,v)=>v?classes.add(k):classes.delete(k),contains:k=>classes.has(k)},
        append(...nodes){for(const n of nodes){this.children.push(n);n.parent=this;}},
        replaceChildren(){this.children=[]},
        remove(){if(this.parent)this.parent.children=this.parent.children.filter(n=>n!==this);},
        getBoundingClientRect(){return {width:1200,height:180}},
        getAttribute:k=>attrs.get(k)||null,hasAttribute:k=>attrs.has(k),removeAttribute:k=>attrs.delete(k)
      };
      Object.defineProperty(el,"firstElementChild",{get(){return this.children[0]}});
      return el;
    };
    const els=new Map(),document={getElementById(id){if(!els.has(id))els.set(id,make());return els.get(id)},createElement:make,body:make(),documentElement:make()};
    const api=new Function("document","location","window","performance","requestAnimationFrame","setTimeout","getComputedStyle","Image",
      script+"\nreturn {apply,renderLyrics,splitTimed,rows,updateClock,expire,style:()=>lyricStyle};")(
      document,{pathname:"/local/"+kind,hash},{addEventListener(){}},{now:()=>now},()=>{},()=>{},
      ()=>({fontSize:"42px",marginTop:"0px",display:"block"}),function(){});
    return {...api,el:id=>document.getElementById(id),setNow:v=>now=v};
  }
  const lines=[
    {index:0,start_ms:0,end_ms:1000,text:"Old line",parts:[]},
    {index:1,start_ms:1000,end_ms:3000,text:"Alpha beta",parts:[{text:"Alpha ",start_ms:1000,duration_ms:1000},{text:"beta",start_ms:2000,duration_ms:1000}]},
    {index:2,start_ms:3000,end_ms:5000,text:"Next line",parts:[]},
    {index:3,start_ms:5000,end_ms:7000,text:"After that",parts:[]}
  ];
  const timeline={key:"song:source",clock_ms:1500,advance_ms:800,lines};
  const frame={snapshot:{track:{id:"song",title:"Title",artist:"Artist"},state:"playing",duration_ms:8000},
    position_ms:1500,speed:1,lyric:timeline,config:{lyrics_size:42},profiles:[null,null,null,null]};
  const custom={preset:1,lines:3,size:38,animation:2,karaoke:false,active:[249,249,251],inactive:[186,193,206],highlight:[255,216,139],fps:30};
  const active=p=>[...p.rows.values()].filter(r=>r.role!=="exit");
  const current=p=>active(p).find(r=>r.role==="current");
  const pct=w=>parseFloat(w.el.style.getPropertyValue("--sweep"));
  {
    const p=page();
    p.apply(frame);
    assert.deepEqual(active(p).map(r=>r.role),["current","next"]);
    assert.equal(pct(current(p).words[0]),50);
    assert.equal(pct(current(p).words[1]),0);
    p.renderLyrics(1250);
    assert.equal(pct(current(p).words[0]),75);
    const visual=p.splitTimed({...lines[1],parts:[]});
    assert(visual.some(w=>w.duration_ms>0));
    assert(Math.abs(visual.reduce((a,w)=>a+w.duration_ms,0)-2000)<.001);
    // Feed regular 250ms snapshots so no artificial seek resets the nodes.
    const next=active(p).find(r=>r.role==="next");
    for(let now=1250;now<=2500;now+=250){
      p.setNow(now);
      p.apply({...frame,position_ms:now+500,lyric:{...timeline,clock_ms:now+500}});
    }
    assert.equal(current(p),next);
    assert(active(p).some(r=>r.role==="next"));
    assert([...p.rows.values()].some(r=>r.role==="exit"));
    p.apply({...frame,lyric:null});
    assert.equal(p.el("root").hidden,true);
    assert.equal(p.rows.size,0);
  }
  {
    const p=page();
    p.apply({...frame,profiles:[{style:custom,lyric:timeline},null,null,null]});
    assert.equal(active(p).length,3);
    assert.equal(p.el("lyrics").classList.contains("sweep"),true);
    assert.equal(p.el("lyrics").style.getPropertyValue("--sweep-lit"),"rgb(249,249,251)");
    assert.equal(current(p).el.style.getPropertyValue("--row-scale"),"1");
    assert.equal(active(p).find(r=>r.role==="other").el.style.getPropertyValue("--row-scale"),".83");
    assert(pct(current(p).words[0])>0&&pct(current(p).words[0])<100);
  }
  {
    const p=page("#profile=1");
    const style={...custom,preset:9,lines:2,karaoke:true};
    p.apply({...frame,profiles:[null,{style,lyric:timeline},null,null]});
    assert.equal(active(p).length,2);
    assert.equal(pct(current(p).words[0]),50);
    assert.equal(p.el("lyrics").style.getPropertyValue("--sweep-lit"),"rgb(255,216,139)");
    p.apply({...frame,profiles:[null,null,null,null]});
    assert.equal(p.el("root").hidden,true);
  }
  {
    const p=page("#legacy");
    p.apply({...frame,profiles:[{style:custom,lyric:timeline},null,null,null]});
    assert.equal(p.style(),null);
    assert.deepEqual(active(p).map(r=>r.role),["current","next"]);
    assert.equal(pct(current(p).words[0]),50);
  }
  {
    const p=page();
    const style={...custom,animation:0};
    p.apply({...frame,profiles:[{style,lyric:timeline},null,null,null]});
    assert.equal(p.el("lyrics").classList.contains("sweep"),false);
    assert.equal(p.el("lyrics").classList.contains("anim-none"),true);
  }
  {
    const p=page("","progress");
    p.apply(frame);
    p.updateClock(1000);
    assert.equal(p.el("root").hidden,false);
    assert.equal(p.el("fill2").style.getPropertyValue("width"),"18.750%");
    assert.equal(p.rows.size,0);
  }
  assert(html.includes('.lyric-row[data-role="next"]{top:76%;transform:translate(-50%,-50%) scale(.83);opacity:.85}'));
  assert(html.includes(".anim-slide .lyric-row{transition-property:top,transform,opacity}"));
  assert(html.includes("#lyrics.custom.sweep .lyric-row"));
}
runRegression(readFileSync(new URL("../assets/overlays/obs.html",import.meta.url),"utf8"),assert);
console.log("OBS overlay regression checks passed");
