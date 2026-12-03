/* Luna UI kit: shared behavior for every mockup page (static: no real logic). */
(function(){
var r=document.documentElement,K='luna-mock-theme';
function setT(t){r.setAttribute('data-theme',t);try{localStorage.setItem(K,t)}catch(e){}
 [].forEach.call(document.querySelectorAll('[data-themebtn]'),function(b){b.textContent='Theme: '+t})}
var t='dark';try{t=localStorage.getItem(K)||'dark'}catch(e){}setT(t);
function tab(el){var v=el.getAttribute('data-tab'),g=v.split(':')[0];
 [].forEach.call(document.querySelectorAll('[data-tab^="'+g+':"]'),function(b){b.classList.toggle('on',b===el)});
 [].forEach.call(document.querySelectorAll('[data-panel^="'+g+':"]'),function(p){p.hidden=p.getAttribute('data-panel')!==v})}
document.addEventListener('click',function(e){
 var T=e.target,x;
 if(T.closest('[data-themebtn]'))setT(r.getAttribute('data-theme')==='dark'?'light':'dark');
 if((x=T.closest('[data-tab]')))tab(x);
 if((x=T.closest('[data-set]'))){var a=x.getAttribute('data-set').split('|'),el=document.querySelector(a[0]);if(el)el.setAttribute(a[1],a[2])}
 if((x=T.closest('[data-toggle]'))){var b=x.getAttribute('data-toggle').split('|'),e2=document.querySelector(b[0]);if(e2){if(b[1]==='hidden')e2.hidden=!e2.hidden;else e2.classList.toggle(b[1])}}
 if((x=T.closest('[data-open]'))){var o=document.getElementById(x.getAttribute('data-open'));if(o)o.hidden=false}
 if((x=T.closest('[data-close]'))){var c=document.getElementById(x.getAttribute('data-close'));if(c)c.hidden=true}
 if((x=T.closest('[data-step]'))){var i=x.parentNode.querySelector('.val');if(i)i.value=Math.max(1,(parseInt(i.value,10)||0)+parseInt(x.getAttribute('data-step'),10))}
 if((x=T.closest('[data-dd]'))){var d=x.closest('.dd');if(d)d.classList.toggle('open')}
 if((x=T.closest('.tog'))&&!x.classList.contains('dis')){x.classList.toggle('on');var g=x.getAttribute('data-gate');if(g){var s=document.querySelector(g);if(s){var on=x.classList.contains('on');s.style.opacity=on?1:.4;s.style.pointerEvents=on?'':'none'}}}
 if((x=T.closest('.cb'))&&!T.closest('.listed,.dis'))x.classList.toggle('on');
 if((x=T.closest('[data-seg]>.btn')))[].forEach.call(x.parentNode.children,function(c2){c2.classList.toggle('on',c2===x)});
 if((x=T.closest('[data-rg] .opt-r'))){[].forEach.call(x.closest('[data-rg]').querySelectorAll('.opt-r .rd'),function(q){q.classList.remove('on')});var q2=x.querySelector('.rd');if(q2)q2.classList.add('on')}
});
/* maximize <-> restore glyph, as a real window would swap it */
document.addEventListener('click',function(e){var b=e.target.closest('.wb');if(!b||b.classList.contains('x'))return;
 var t=b.getAttribute('title');if(t!=='Maximize'&&t!=='Restore')return;
 var max=t==='Maximize';b.setAttribute('title',max?'Restore':'Maximize');
 b.innerHTML=max?'<svg viewBox="0 0 10 10"><path d="M3 1.5h5.5V7M1.5 3H7v5.5H1.5z"/></svg>':'<svg viewBox="0 0 10 10"><rect x="1.5" y="1.5" width="7" height="7" rx="1"/></svg>'});
/* any label that ends in an ellipsis and really is cut gets its full text as a tooltip (mockup stand-in for the real title attribute) */
var tt;function titles(){[].forEach.call(document.querySelectorAll('body *'),function(el){
 if(getComputedStyle(el).textOverflow!=='ellipsis')return;
 var cut=el.scrollWidth>el.clientWidth+1;
 if(cut&&!el.title){el.title=el.textContent.replace(/\s+/g,' ').trim();el.setAttribute('data-autotitle','1')}
 else if(!cut&&el.getAttribute('data-autotitle')){el.removeAttribute('title');el.removeAttribute('data-autotitle')}})}
function later(){clearTimeout(tt);tt=setTimeout(titles,150)}
window.addEventListener('load',later);window.addEventListener('resize',later);
if(window.MutationObserver)new MutationObserver(later).observe(document.documentElement,{childList:true,subtree:true,characterData:true});
})();
