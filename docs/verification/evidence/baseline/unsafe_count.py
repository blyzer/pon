"""Count and sort unsafe Rust per crate and file. Usage: unsafe_count.py [repository]"""
import re,os,sys,collections
R=sys.argv[1] if len(sys.argv)>1 else '.'
def blank(s):
    # replace comments / strings / chars by spaces, keep newlines
    o=[];i=0;n=len(s)
    def sp(t): return ''.join(c if c=='\n' else ' ' for c in t)
    while i<n:
        c=s[i]
        if s.startswith('//',i):
            j=s.find('\n',i); j=n if j<0 else j; o.append(sp(s[i:j])); i=j;continue
        if s.startswith('/*',i):
            d=1;j=i+2
            while j<n and d:
                if s.startswith('/*',j): d+=1;j+=2
                elif s.startswith('*/',j): d-=1;j+=2
                else:j+=1
            o.append(sp(s[i:j]));i=j;continue
        m=re.compile(r'(?:b|c)?r(#*)"').match(s,i)
        if m and not (i and (s[i-1].isalnum() or s[i-1]=='_')):
            e='"'+m.group(1); j=s.find(e,m.end()); j=n if j<0 else j+len(e); o.append(sp(s[i:j]));i=j;continue
        if c=='"':
            j=i+1
            while j<n and s[j]!='"': j+=2 if s[j]=='\\' else 1
            o.append(sp(s[i:j+1]));i=j+1;continue
        if c=="'":
            m=re.compile(r"'(\\x..|\\u\{[^}]*\}|\\.|[^\\'])'",re.S).match(s,i)
            if m: o.append(sp(m.group()));i=m.end();continue
        o.append(c);i+=1
    return ''.join(o)
def close(s,i):
    d=0
    for j in range(i,len(s)):
        if s[j]=='{':d+=1
        elif s[j]=='}':
            d-=1
            if not d:return j
    return len(s)
cats=[('jit_call_transmute',r'transmute'),('libc_syscall',r'\blibc::|\bdl(open|sym|close)\b'),('ffi_other',r'\bffi::|\b(sqlite3|SSL|EVP|BIO|LZMA|lzma|ZSTD|BZ2|deflate|inflate)_\w+'),
('raw_field_deref',r'\(\*\s*[^)]+\)\s*\.|&(mut )?\*|(?<![\w)\]])\*[a-z_]\w*(\.|\b)'),('raw_slice',r'from_raw_parts|copy_nonoverlapping|ptr::copy'),('ptr_read_write',r'\.read\(\)|\.write\(|ptr::(read|write)|read_unaligned|read_volatile'),
('box_from_raw_dealloc',r'Box::from_raw|dealloc|\balloc\(|CString::from_raw|drop_in_place'),('cstr',r'CStr::from_ptr'),('unchecked',r'_unchecked|assume_init'),('static_mut_or_cell',r'static mut|\.get\(\)|addr_of'),('internal_pon_call',r'\b(pon_\w+|crate::\w+|super::\w+|abi::\w+|abstract_op::\w+)')]
T=collections.defaultdict(collections.Counter);F=collections.defaultdict(collections.Counter);ex=collections.defaultdict(list)
for c in sorted(x for x in os.listdir(R) if x.startswith('pon')):
  for d,_,fs in os.walk(f'{R}/{c}'):
    if '/vendor' in d or '/target' in d: continue
    for f in fs:
      if not f.endswith('.rs'):continue
      p=os.path.join(d,f); src=open(p).read(); b=blank(src); lines=src.split('\n')
      rel=os.path.relpath(p,R)
      # test mod ranges
      tr=[]
      for m in re.finditer(r'#\[cfg\((all\()?test[^\]]*\]\s*(#\[[^\]]*\]\s*)*(pub(\([^)]*\))?\s+)?mod\s+\w+\s*\{',b): tr.append((m.start(),close(b,m.end()-1)))
      test_file='/tests/' in rel or f.endswith('_test.rs') or '/benches/' in rel
      for m in re.finditer(r'\bunsafe\b',b):
        t=test_file or any(a<=m.start()<=z for a,z in tr)
        rest=b[m.end():m.end()+200]
        ln=b.count('\n',0,m.start())
        k=None
        if re.match(r'\s*\{',rest):
            k='block'; i=b.index('{',m.end()); e=close(b,i); body=b[i:e]
            doc=any('SAFETY' in lines[x].upper() for x in range(max(0,ln-6),ln+1)) or any('SAFETY' in l.upper() for l in lines[ln+1:ln+3])
        elif re.match(r'\s*(extern\s*("[^"]*"|\s+)?\s*)?fn\s+\w',rest):
            k='extern_unsafe_fn' if re.match(r'\s*extern',rest) else 'unsafe_fn'
            j=ln-1;doc=False
            while j>=0 and lines[j].strip()[:2] in('//','#[','/*','* ') : 
                doc|='SAFETY' in lines[j].upper(); j-=1
        elif re.match(r'\s*impl',rest): k='unsafe_impl'; doc=any('SAFETY' in l.upper() for l in lines[max(0,ln-5):ln+1])
        elif re.match(r'\s*(extern\s*)?fn\s*\(|\s*extern\s*fn\s*\(|\s*extern\s*\(',rest) : k='fnptr_type';doc=None
        elif re.match(r'\s*extern\s*\{',rest): k='extern_block';doc=None
        elif re.match(r'\s*\(',rest): k='attr';doc=None
        else: k='other';doc=None
        tag=('test:' if t else '')+k
        T[c][tag]+=1;F[rel][tag]+=1
        if doc: T[c][tag+'+S']+=1;F[rel][tag+'+S']+=1
        if k=='block' and not t:
            T[c]['blocklines']+=body.count('\n')+1
            T[c]['L>20']+= body.count('\n')>20
            hit=False
            for cn,cr in cats:
                if re.search(cr,body): T['CAT '+c][cn]+=1;hit=True;ex[cn].append(f'{rel}:{ln+1}')
            if not hit:T['CAT '+c]['uncategorised']+=1
      for nme,rx in [('extern_C_fn_def',r'extern\s*fn\s+\w+|extern\s+fn\s+\w+'),('catch_unwind',r'catch_unwind'),('static_mut',r'static\s+mut\s')]:
        q=len(re.findall(rx,b))
        # 'extern "C"' blanked to extern   fn
        T[c][nme]+=q;F[rel][nme]+=q
      T[c]['no_mangle']+=len(re.findall(r'no_mangle',b)); T[c]['naked_or_asm']+=len(re.findall(r'\basm!|naked',b))
for k in T: print(k,dict(T[k]))
print()
for r,ctr in sorted(F.items(),key=lambda x:-x[1]['block'])[:45]: print(r,dict(ctr))
