import sys
sys.stdout.reconfigure(line_buffering=True)
import json,subprocess,os,re,collections,concurrent.futures as cf,time
rows=json.load(open('out/results.json',encoding='utf-8-sig'))
def run(a):
    return subprocess.run(a,capture_output=True,text=True,encoding='utf-8',errors='replace').stdout
T=r'C:\Program Files\Tesseract-OCR\tesseract.exe'
def job(r):
    for k,p in(('x1','out/'),('x3','out/x3_')):
        r['tess_'+k]=run([T,p+r['file'],'-','--psm','6'])
        r['ocrs_'+k]=if len(sys.argv)>1:
    run(['ocrs',p+r['file']])
    run(['ocrs','out/x3_0000.png'])
    t=time.time()
    with cf.ThreadPoolExecutor(4) as e:list(e.map(job,rows))
    print('bundled engines seconds',round(time.time()-t))
n=lambda s:re.sub(r'\s+','',s or '')
eng=['x1','x1pad','x2pad','x3pad','x4pad']+(['tess_x1','tess_x3','ocrs_x1','ocrs_x3'] if len(sys.argv)>1 else [])
def table(name,f):
    g=collections.defaultdict(list)
    for r in rows:g[f(r)].append(r)
    print('==',name)
    for k,v in g.items():print(str(k).ljust(18),len(v),*(f"{e}={100*sum(n(r[e])==n(r['text']) for r in v)/len(v):.0f}" for e in eng))
table('all',lambda r:'all');table('px',lambda r:r['px']);table('theme',lambda r:r['theme']);table('font',lambda r:r['font']);table('text',lambda r:r['text']);table('hint',lambda r:r['hint'])
for e in ('x2pad','x3pad','x4pad'):
    c=collections.Counter((r['text'],r[e]) for r in rows if n(r[e])!=n(r['text']));print('misses',e,json.dumps(c.most_common(45)))
