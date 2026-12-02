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
})();
