// Metadata operations use continuous pixel coordinates. All public control
// positions are centre indices, regardless of the band's storage convention.
const positive = n => Number.isSafeInteger(n) && n > 0 && n <= 0x7fffffff;
const pair = p => Array.isArray(p) && p.length === 2 && p.every(Number.isFinite);
function transform(grid, frame) {
  const { width, height, affine, pixel } = grid;
  if (!frame?.trim() || frame !== grid.frame || !positive(width) || !positive(height)
      || !["corner","center"].includes(pixel) || affine.length !== 6 || !affine.every(Number.isFinite))
    throw RangeError("Invalid grid or frame mismatch");
  const [a,b,c,d,e,f] = affine, det = a*e-b*d, shift = pixel === "corner" ? 0.5 : 0;
  if (!det || !Number.isFinite(det)) throw RangeError("Singular affine");
  return ([x,y]) => {
    const indices = [(e*(x-c)-b*(y-f))/det-shift, (a*(y-f)-d*(x-c))/det-shift];
    if (!pair(indices)) throw RangeError("Pixel overflow");
    return indices;
  };
}
// Columns in one turn of longitude, for a WGS 84 grid whose columns run
// along parallels. Any other grid has no period and never wraps.
const period = ({frame,affine:[a,b,,d]}) => frame === "WGS84" && !b && !d ? 360/Math.abs(a) : 0;
function bounds(grid, {x,y,width,height}) {
  if (![x,y].every(Number.isSafeInteger) || x < 0 || y < 0 || !positive(width) ||
      !positive(height) || x+width > grid.width || y+height > grid.height)
    throw RangeError("Invalid raster window");
}
export function cropGrid(grid, window, actual) {
  transform(grid, grid.frame);
  bounds(grid,window);
  const {x,y,width,height} = window, [a,b,c,d,e,f] = grid.affine;
  const crop = {...grid,width,height,affine:[a,b,c+a*x+b*y,d,e,f+d*x+e*y]};
  transform(crop,grid.frame);
  if (actual && (["width","height","frame","pixel"].some(k => crop[k] !== actual[k]) ||
      actual.affine.length !== 6 || crop.affine.some((v,i) => v !== actual.affine[i])))
    throw RangeError("Crop transform mismatch");
  return crop;
}
export function registration(grid, {frame,controls}) {
  const invert = transform(grid, frame), ids = new Set(), turn = period(grid);
  if (controls.length > 10000) throw RangeError("Control limit");
  const [a,b,,d,e] = grid.affine;
  let count = 0, sum = 0, max = 0, pixelSum = 0, pixelMax = 0;
  const rows = controls.map(({id, observed, reference}) => {
    if (!id?.trim() || ids.has(id)) throw Error("Missing or duplicate control ID");
    ids.add(id);
    if (!observed || !reference) return {id,reason:"missing"};
    if (!pair(observed) || !pair(reference)) throw RangeError("Invalid control");
    let [i,j] = invert(reference);
    // Compare along the shorter way round, whichever longitudes the grid uses.
    if (turn) i += turn*Math.round((observed[0]-i)/turn);
    if (observed[0] < -0.5 || observed[0] >= grid.width-0.5 ||
        observed[1] < -0.5 || observed[1] >= grid.height-0.5) return {id,reason:"outside"};
    const du = observed[0]-i, dv = observed[1]-j, dx = a*du+b*dv, dy = d*du+e*dv;
    const norm = Math.hypot(dx,dy), pixels = Math.hypot(du,dv);
    count++;
    sum += norm**2;
    pixelSum += pixels**2;
    if (!Number.isFinite(sum+pixelSum)) throw RangeError("Residual overflow");
    max = Math.max(max,norm);
    pixelMax = Math.max(pixelMax,pixels);
    return {id,du,dv,dx,dy,norm,pixels};
  });
  return {rows,count,units:frame === "WGS84" ? "degrees" : "m",
    rmse:count ? Math.sqrt(sum/count) : null, max:count ? max : null,
    pixelRmse:count ? Math.sqrt(pixelSum/count) : null, pixelMax:count ? pixelMax : null};
}

// Allow a few units of floating-point roundoff in inverse pixel coordinates.
// Use the same allowance for candidate selection and closed-edge clipping.
const roundoff = n => 4 * Number.EPSILON * Math.max(1, Math.abs(n));

// Closed rectangle contact. Clip each edge parametrically. In the absence
// of boundary contact, parity at any one corner decides the entire block.
function touches(rings,x,y,right,bottom) {
  x -= roundoff(x); y -= roundoff(y);
  right += roundoff(right); bottom += roundoff(bottom);
  let inside = false;
  for (const ring of rings) for (let i=1; i<ring.length; i++) {
    const [u,v] = ring[i-1], [s,t] = ring[i];
    if ((v>y) !== (t>y) && x < u+(s-u)*(y-v)/(t-v)) inside = !inside;
    let lo=0, hi=1;
    for (const [start,step,min,max] of [[u,s-u,x,right],[v,t-v,y,bottom]]) {
      if (!step) {
        if (start<min || start>max) hi = -1;
      } else {
        const l=(min-start)/step, h=(max-start)/step;
        lo = Math.max(lo,Math.min(l,h));
        hi = Math.min(hi,Math.max(l,h));
      }
    }
    if (lo<=hi) return true;
  }
  return inside;
}
export function planWindows(grid, geometry, {blockWidth:w,blockHeight:h,maxWork=2000000,maxWindows=65536}) {
  const invert = transform(grid,geometry.frame);
  if (![w,h,maxWork,maxWindows].every(positive)) throw RangeError("Invalid raster limits");
  const polys = geometry.type === "Polygon" ? [geometry.coordinates] :
    geometry.type === "MultiPolygon" ? geometry.coordinates : null;
  if (!polys) throw TypeError("Expected Polygon or MultiPolygon");
  const found = new Map(), turns = period(grid) ? [0,-period(grid),period(grid)] : [0];
  let i0=grid.width, j0=grid.height, i1=0, j1=0, work=0;
  for (const poly of polys) {
    let left=Infinity, top=Infinity, right=-Infinity, bottom=-Infinity, vertices=0;
    if (!poly.length) throw RangeError("Missing ring");
    const rings = poly.map(ring => {
      vertices += ring.length;
      if ((work+=ring.length)>maxWork) throw RangeError("Work limit");
      if (ring.length<4 || ring[0].some((v,k)=>v!==ring.at(-1)[k])) throw Error("Expected closed ring");
      return ring.map(point => {
        if (!pair(point)) throw RangeError("Invalid XY");
        const [i,j] = invert(point), x=i+0.5, y=j+0.5;
        left=Math.min(left,x); right=Math.max(right,x);
        top=Math.min(top,y); bottom=Math.max(bottom,y);
        return [x,y];
      });
    });
    // A WGS 84 polygon is in -180..180. Repeat it a turn either way so
    // that it also meets a grid whose own longitudes are 0..360.
    for (const turn of turns) {
      const l=left+turn, r=right+turn;
      const col0=Math.max(0,Math.ceil((l-roundoff(l))/w)-1);
      const col1=Math.min(Math.ceil(grid.width/w)-1,Math.floor((r+roundoff(r))/w));
      const row0=Math.max(0,Math.ceil((top-roundoff(top))/h)-1);
      const row1=Math.min(Math.ceil(grid.height/h)-1,Math.floor((bottom+roundoff(bottom))/h));
      if (col1<col0 || row1<row0) continue;
      work += (row1-row0+1)*(col1-col0+1)*vertices;
      if (work>maxWork) throw RangeError("Work limit");
      const turned = turn ? rings.map(ring => ring.map(([x,y]) => [x+turn,y])) : rings;
      for (let row=row0;row<=row1;row++) for (let col=col0;col<=col1;col++) {
        const id=row+","+col, x=col*w, y=row*h;
        const endX=Math.min(x+w,grid.width), endY=Math.min(y+h,grid.height);
        if (found.has(id) || !touches(turned,x,y,endX,endY)) continue;
        if (found.size>=maxWindows) throw RangeError("Window limit");
        found.set(id,{id,row,col,x,y,width:endX-x,height:endY-y});
        i0=Math.min(i0,x); j0=Math.min(j0,y); i1=Math.max(i1,endX); j1=Math.max(j1,endY);
      }
    }
  }
  return {windows:[...found.values()].sort((a,b)=>a.row-b.row || a.col-b.col),
    atlas:found.size ? {x:i0,y:j0,width:i1-i0,height:j1-j0} : null};
}

export function terrariumReader(grid,{encoding,stride,tileSize,read,maxBytes=16*1024*1024}) {
  transform(grid,grid.frame);
  if (encoding!=="terrarium" || ![3,4].includes(stride) || !positive(tileSize) ||
      !positive(maxBytes) || !grid.datum?.trim() || grid.units!=="m" ||
      (grid.scale??1)!==1 || (grid.offset??0)!==0 || grid.axes?.length) throw Error("Invalid Terrarium metadata");
  const spec={...grid};
  return { async readWindow(window) {
    const {x,y,width,height,signal} = window;
    signal?.throwIfAborted();
    bounds(spec,window);
    const size=width*height;
    if (9*size+stride*Math.min(tileSize,spec.width)*Math.min(tileSize,spec.height)>maxBytes)
      throw RangeError("Terrarium byte limit");
    const data=new Float64Array(size), valid=new Uint8Array(size);
    for (let v=y-y%tileSize; v<y+height; v+=tileSize) for (let u=x-x%tileSize; u<x+width; u+=tileSize) {
      signal?.throwIfAborted();
      const w=Math.min(tileSize,spec.width-u), h=Math.min(tileSize,spec.height-v);
      const tile=await read({x:u,y:v,width:w,height:h,signal});
      signal?.throwIfAborted();
      if (tile==null) continue;
      const {bytes,datum}=tile;
      if (datum!==spec.datum || tile.x!==u || tile.y!==v || tile.width!==w || tile.height!==h ||
          !(bytes instanceof Uint8Array || bytes instanceof Uint8ClampedArray) || bytes.length!==w*h*stride)
        throw Error("Invalid Terrarium extent, datum or bytes");
      for (let j=Math.max(y,v);j<Math.min(y+height,v+h);j++) for (let i=Math.max(x,u);i<Math.min(x+width,u+w);i++) {
        const k=((j-v)*w+i-u)*stride, out=(j-y)*width+i-x;
        if (stride===4 && bytes[k+3]!==255) continue;
        const z=bytes[k]*256+bytes[k+1]+bytes[k+2]/256-32768;
        if (z===spec.noData) continue;
        data[out]=z;
        valid[out]=1;
      }
    }
    return {data,valid};
  }};
}
