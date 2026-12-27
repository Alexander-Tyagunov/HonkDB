"""the large picture: python3 hero.py OUT.png [width]"""
import os,sys
exec(open(os.path.join(os.path.dirname(os.path.abspath(__file__)),'goose.py')).read())
n=int(sys.argv[2]) if len(sys.argv)>2 else 2048
render(sys.argv[1],(n,n*13//16),int(sys.argv[3]) if len(sys.argv)>3 else 64,az=36,dist=11.4,tgt=(-.78,0,2.2))
