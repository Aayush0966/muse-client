(expected, a) => {
  if (location.href !== expected) return {error:true};
  const tidy = (s,n) => String(s || "").replace(/\s+/g," ").trim().slice(0,n);
  const label = e => tidy(e.getAttribute("aria-label") || e.labels?.[0]?.innerText || e.textContent || e.placeholder,100);
  const privateField = e => /password|passcode|one.time|otp|token|credit.card|cc-|cvv|cvc|secret/i.test(
    [e.type,e.name,e.autocomplete,e.getAttribute("aria-label"),e.placeholder].join(" "));
  const controls = () => Array.from(document.querySelectorAll("a[href],button,input,textarea,[role=button]")).filter(
    e => !e.disabled && !privateField(e) && !/^(hidden|file|password)$/.test(e.type || "") &&
      e.getClientRects().length && getComputedStyle(e).visibility === "visible" && label(e)).slice(0,80);
  const signing = [...document.querySelectorAll('input[type=password],input[autocomplete=one-time-code]')].some(
    el=>el.getClientRects().length>0);
  if (a.op==="read") {
    if (!document.body || signing) return {error:true};
    const walker=document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
    const text=[];
    let count=0, node;
    while ((node=walker.nextNode()) && count<5000) {
      const e=node.parentElement;
      if (!e || e.closest("input,textarea,select,[contenteditable],script,style,noscript,[hidden],[aria-hidden=true]") ||
          !e.getClientRects().length || getComputedStyle(e).visibility!=="visible") continue;
      const part=tidy(node.textContent,5000-count);
      if(part){text.push(part);count+=part.length+1;}
    }
    return {title:tidy(document.title,120), text:text.join(" ").slice(0,5000), controls:controls().map(label)};
  }
  if(a.op==="scroll"){scrollBy(0,a.pixels);return {scroll_y:Math.round(scrollY)};}
  if (signing) return {error:true};
  const matches=controls().filter(e=>label(e)===a.label);
  if(matches.length!==1) return {error:true};
  const e=matches[0];
  const spec={tag:e.tagName,type:e.type || "",href:e instanceof HTMLAnchorElement ? e.href : ""};
  if ((a.op==="target" && a.click) || a.op==="click") {
    if(e instanceof HTMLAnchorElement && (e.hasAttribute("download") || (e.target && e.target!=="_self")
      || new URL(e.href).origin!==location.origin)) return {error:true};
  } else if (!(e instanceof HTMLTextAreaElement || (e instanceof HTMLInputElement && /^(text|search|url)$/.test(e.type)))
             || e.readOnly) return {error:true};
  if(a.op==="target")return spec;
  if(!a.target || Object.keys(spec).some(k=>spec[k]!==a.target[k]))return {error:true};
  if(a.op==="click"){e.click();return {click_dispatched:true};}
  if(a.op==="type"){
    e.focus();
    const proto=e instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
    Object.getOwnPropertyDescriptor(proto,"value").set.call(e,a.text);
    e.dispatchEvent(new Event("input",{bubbles:true}));
    return {text_entered:true};
  }
  return {error:true};
}
