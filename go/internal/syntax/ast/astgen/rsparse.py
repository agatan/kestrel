import re,sys,glob
def strip_comments(s):
    return re.sub(r'//[^\n]*','',s)
def match_brace(s,i):
    # s[i]=='{'
    d=0
    j=i
    while j<len(s):
        c=s[j]
        if c=='"':
            j+=1
            while s[j]!='"':
                if s[j]=='\\': j+=1
                j+=1
        elif c=='\'' and j+2<len(s) and s[j+2]=='\'': j+=2
        elif c=='{': d+=1
        elif c=='}':
            d-=1
            if d==0: return j
        j+=1
    raise Exception('unbalanced')
def parse(files):
    nodes=[];impls=[];fns=[];traits={}
    for f in files:
        s=strip_comments(open(f).read())
        for m in re.finditer(r'ast_node!\(\s*([A-Za-z]+):\s*([A-Z_|\s]+)\)',s):
            nodes.append((m.group(1),[k.strip() for k in m.group(2).split('|')]))
        for m in re.finditer(r'impl ([A-Za-z]+) for ([A-Za-z]+) \{\}',s):
            impls.append((m.group(1),m.group(2)))
        for m in re.finditer(r'\n(impl|pub trait) ([A-Za-z]+)(?:: AstNode)? \{',s):
            kind,name=m.group(1),m.group(2)
            b=m.end()-1; e=match_brace(s,b)
            body=s[b+1:e]
            for fm in re.finditer(r'(pub )?fn ([a-z_0-9]+)(<[^>]*>)?\(([^)]*)\)(?: -> ([^{]+))?\{',body):
                fb=fm.end()-1; fe=match_brace(body,fb)
                fns.append(dict(owner=name,trait=(kind=='pub trait'),pub=bool(fm.group(1)) or kind=='pub trait',name=fm.group(2),params=fm.group(4).strip(),ret=(fm.group(5) or '').strip(),body=body[fb+1:fe].strip(),file=f))
    return nodes,impls,fns
if __name__=='__main__':
    nodes,impls,fns=parse(sorted(glob.glob('crates/ktrs_syntax/src/ast/*.rs')))
    print(len(nodes),'nodes',len(impls),'impls',len(fns),'fns')
    one=[f for f in fns if '\n' not in f['body']]
    print('single-line bodies',len(one))
    import collections
    c=collections.Counter()
    for f in one:
        b=re.sub(r'\b[A-Z][A-Z_]+\b','K',f['body'])
        b=re.sub(r'\bKt[A-Za-z]+\b','T',b)
        b=re.sub(r'\b[a-z_]+\(t\)','m(t)',b)
        c[b]+=1
    for k,v in c.most_common(45): print(v,k)
