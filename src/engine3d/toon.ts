import * as T from "three";
import type { PetId } from "./types";

const vertexShader = `
#include <skinning_pars_vertex>
attribute float region;
attribute vec3 smoothNormal;
varying vec3 rest, N, viewDir;
varying vec2 st;
varying float part;
uniform vec2 viewport;
void main(){
  vec3 transformed=position;
  vec3 objectNormal=smoothNormal;
  #include <skinbase_vertex>
  #include <skinning_vertex>
  #include <skinnormal_vertex>
  N=normalize(normalMatrix*objectNormal);
  vec4 mv=modelViewMatrix*vec4(transformed,1.);
  gl_Position=projectionMatrix*mv;
  #ifdef HULL
    // Offset in screen space so zoom does not alter the ink weight.
    vec2 slope=N.xy*projectionMatrix[1][1];
    slope.x*=viewport.y/viewport.x;
    vec2 dir=slope*viewport;
    gl_Position.xy+=dir/max(length(dir),viewport.y*.8)*4.*gl_Position.w/viewport;
    // Push the rear shell behind the surface at tight concave folds.
    gl_Position.z+=(region>1.5&&region<3.5?.002:.009)/gl_Position.w;
  #endif
  rest=position;
  part=region;
  st=uv;
  viewDir=-mv.xyz;
}`;

const fragmentShader = `
varying vec3 rest,N,viewDir;
varying vec2 st;
varying float part;
uniform sampler2D atlas;
uniform vec2 gaze;
uniform float expression,blink,charge;
const vec3 ginger=vec3(248.,104.,43.)/255.;
const vec3 ivory=vec3(255.,239.,201.)/255.;
const vec3 cocoa=vec3(69.,43.,52.)/255.;
const vec3 amber=vec3(255.,214.,51.)/255.;
float band(float d){
  float w=max(.001,fwidth(d)*.58);
  return smoothstep(-w,w,d);
}
float spot(vec2 p,vec2 radii){
  return band(1.-length(p/radii));
}

void main(){
  vec2 p=vec2(abs(rest.x),rest.y);
  float y=rest.y,t=st.y;
  vec4 face=vec4(0.);
  float glow=0.;
  #ifdef PIKACHU
  vec3 base=amber;
  float yellow=1.;
  const vec3 chestnut=vec3(140.,83.,36.)/255.;
  if(part<.5){
    if(rest.z>.08&&y>1.09){
      // Measure the disc on the curved cheek, not a flat projection.
      vec2 cheek=vec2(.68*(p.x-.41)-.73*(rest.z-.451),y-1.316);
      glow=spot(cheek,vec2(.154,.121));
      base=mix(base,vec3(240.,74.,62.)/255.,glow);
      yellow=1.-glow;
    }else if(rest.z<-.1){
      float stripe=max(spot(vec2(p.x,y-.87+.45*p.x*p.x),vec2(.395,.064)),
                       spot(vec2(p.x,y-.661+.41*p.x*p.x),vec2(.46,.068)));
      base=mix(base,chestnut,stripe);
      yellow=1.-stripe;
    }
  }else if(part<1.5){
    float cap=band(t-.657+.047*cos(6.283185*st.x));
    base=mix(base,vec3(44.,34.,30.)/255.,cap);
    yellow=1.-cap;
  }else if(part>4.5){
    float root=band(.814-y-.118*rest.x+.022*sin(rest.x*74.));
    base=mix(base,chestnut,root);
    yellow=1.-root;
  }
  #else
  vec3 base=ginger;
  if(part<.5){
    if(y<.985){
      base=mix(cocoa,ginger,band(y-.63+.12*p.x));
      float bib=spot(p-vec2(0.,.854),vec2(.297,.125));
      base=mix(base,ivory,bib*step(.0,rest.z));
    }else{
      // Extend the mask around the cheek along its arc, with no planar cutoff at the side.
      vec2 arc=p+vec2(.67*(1.-smoothstep(-.27,.51,rest.z))+.61*(1.-smoothstep(-.35,-.07,rest.z)),0.);
      float furPatch=spot(arc-vec2(.686,1.455),vec2(.338,.307));
      base=mix(base,vec3(.71,.222,.127),furPatch);
      float mask=spot(arc-vec2(.513,1.294),vec2(.507,.218));
      float muzzle=spot(arc-vec2(0.,1.29),vec2(.331,.233));
      float brow=spot(vec2(arc.x-.308,y-1.697+(arc.x-.308)*.27),vec2(.107,.056));
      base=mix(base,ivory,max(brow,max(muzzle,mask)));
      float blush=spot(arc-vec2(.527,1.302),vec2(.095,.046));
      base=mix(base,vec3(1.,.5,.407),blush);
      glow=blush;
    }
  }else if(part<1.5){
    float u=min(st.x,1.-st.x);
    float inner=spot(vec2(u,t-.473),vec2(.157,.321));
    base=mix(ginger,ivory,band(.256-u));
    base=mix(base,mix(cocoa,vec3(.85,.38,.31),smoothstep(.56,.72,t)),inner);
  }else if(part<2.5){
    base=mix(ginger,cocoa,band(t-.28));
  }else if(part<3.5){
    base=cocoa;
  }else if(part>4.5){
    base=mix(ginger,vec3(.72,.207,.111),band(cos(t*29.)));
    base=mix(base,ivory,band(t-.837));
  }
  #endif
  if(part<.5&&rest.z>.25&&y>.985){
      #ifdef PIKACHU
      vec2 q=vec2(rest.x,1.428-y)*438.;
      const float eyeY=31.;
      #else
      vec2 q=vec2(rest.x,1.415-y)*320.;
      const float eyeY=12.;
      #endif
      if(abs(q.x)>53. && abs(q.x)<172. && abs(q.y)<88.){
        q-=gaze*vec2(7.,5.);
        q.y=(q.y+eyeY)/max(.12,1.-blink*.88)-eyeY;
      }
      vec2 origin=vec2(mod(expression,4.),floor(expression/4.));
      vec2 local=q/vec2(512.,320.)+.5;
      if(max(abs(local.x-.5),abs(local.y-.5))<.495 && rest.z>.25){
        // Keep a subpixel smile readable on a 160 px desktop pet.
        face=texture2D(atlas,(origin+local)/vec2(4.,2.),-1.);
        float footprint=clamp(length(fwidth(q))*.707,1.,11.);
        float aa=footprint/32.;
        float bias=abs(q.x)<53.?clamp((footprint-3.)/36.,0.,.14):0.;
        face.a=smoothstep(.5-aa,.5+aa,face.a+bias);
      }
  }
  vec3 n=normalize(N);
  float light=dot(n,normalize(vec3(-.45,.78,.55)));
  float lit=smoothstep(-.21,-.103,light);
  float high=smoothstep(.82,.895,light);
  vec3 shade=base*vec3(.87,.727,.575);
  #ifdef PIKACHU
  shade=mix(shade,vec3(217.,147.,24.)/255.,yellow);
  #endif
  vec3 col=mix(shade,base,lit);
  col=mix(col,vec3(1.,.955,.829),high*(.116+.19*base.r));
  float edge=pow(1.-max(0.,dot(n,normalize(viewDir))),3.);
  col=mix(col,vec3(1.,.887,.68),edge*.33);
  #ifdef PIKACHU
  // A soft amber contact band separates the forelegs from the belly.
  if(part>1.5&&part<2.5)col=mix(col,shade,.54*smoothstep(.34,.94,edge));
  #endif
  col+=charge*(glow*vec3(.4,.38,.04)+edge*.23)*amber;
  gl_FragColor=vec4(mix(col,face.rgb,face.a),1.);
}`;

export function toon(atlas: T.Texture, petId: PetId) {
  const uniforms = {
    gaze: { value: new T.Vector2() },
    expression: { value: 0 },
    blink: { value: 0 },
    atlas: { value: atlas },
    charge: { value: 0 },
  };
  const fill = new T.ShaderMaterial({
    vertexShader,
    fragmentShader,
    uniforms,
    defines: petId === "pikachu" ? { PIKACHU: 1 } : {},
  });
  const viewport = new T.Vector2();
  const outline = new T.ShaderMaterial({
    vertexShader,
    defines: { HULL: 1 },
    uniforms: { viewport: { value: viewport } },
    fragmentShader: "void main(){gl_FragColor=vec4(74./255.,43./255.,17./255.,1.);}",
    side: T.BackSide,
  });
  outline.onBeforeRender = (renderer) => {
    renderer.getSize(viewport);
  };
  return { fill, outline, uniforms };
}
