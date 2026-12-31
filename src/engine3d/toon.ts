import * as T from "three";
import { names } from "./geometry";
import type { PetId } from "./types";

const vertexShader = `
#include <skinning_pars_vertex>
attribute float region;
attribute vec3 smoothNormal;
varying vec3 rest, N, viewDir;
varying vec2 st;
varying float part;
uniform vec2 viewport;
#ifdef GENGAR
uniform float crest;
#endif
#if defined(PIKACHU) && !defined(HULL)
varying vec3 shoulderL,shoulderR,palmL,palmR;
vec3 armPoint(mat4 skin,vec3 p){
  return (modelViewMatrix*bindMatrixInverse*skin*bindMatrix*vec4(p,1.)).xyz;
}
#endif
void main(){
  vec3 transformed=position;
  #ifdef GENGAR
    // Spring only the tips above the crown and dorsal surface.
    float back=1.-smoothstep(-.16,.0,position.z);
    float radius=length((position-vec3(0.,1.18,0.))/vec3(.93,1.01,.89));
    transformed.z+=crest*smoothstep(1.02,1.22,radius)*smoothstep(.92,1.42,position.y)
      *(1.-smoothstep(.46,.61,abs(position.x)))*max(back,smoothstep(2.16,2.32,position.y));
  #endif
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
    #ifdef PIKACHU
      // NDC spans two units. 3.2 here expands the silhouette by 1.6 CSS px.
      gl_Position.xy+=dir/max(length(dir),viewport.y*.8)*3.2*gl_Position.w/viewport;
      // Sink the shell behind adjacent skin at the shoulders and soles.
      gl_Position.z+=(region>.5&&region<3.5?.105:.017)/gl_Position.w;
    #elif defined(GENGAR)
      gl_Position.xy+=dir/max(length(dir),viewport.y*.8)*3.3*gl_Position.w/viewport;
      gl_Position.z+=(region>1.5?.06:.017)/gl_Position.w;
    #else
    gl_Position.xy+=dir/max(length(dir),viewport.y*.8)*4.*gl_Position.w/viewport;
    // Push the rear shell behind the surface at tight concave folds.
    gl_Position.z+=(region>1.5&&region<3.5?.002:.009)/gl_Position.w;
    #endif
  #elif defined(PIKACHU)
    mat4 leftArm=getBoneMatrix(float(ARM_L));
    mat4 rightArm=getBoneMatrix(float(ARM_R));
    shoulderL=armPoint(leftArm,vec3(.39,.978,.304));
    shoulderR=armPoint(rightArm,vec3(-.39,.978,.304));
    palmL=armPoint(leftArm,vec3(.213,.546,.54));
    palmR=armPoint(rightArm,vec3(-.213,.546,.54));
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
#ifdef PIKACHU
varying vec3 shoulderL,shoulderR,palmL,palmR;
// Distance to a moving foreleg in view space.
float contact(vec3 a,vec3 b){
  vec3 v=b-a, delta=-viewDir-a;
  float t=clamp(dot(delta,v)/dot(v,v),0.,1.);
  return 1.-smoothstep(.092,.222,length(delta-t*v));
}
#endif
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
  #ifdef GENGAR
  vec3 n=normalize(N);
  float light=dot(n,normalize(vec3(-.425,.756,.55)));
  vec3 col=mix(vec3(50.,36.,92.),vec3(92.,71.,148.),smoothstep(-.42,.24,light))/255.;
  col=mix(col,vec3(138.,114.,201.)/255.,smoothstep(.48,1.,light));
  float edge=pow(clamp(1.-dot(n,normalize(viewDir)),0.,1.),3.);
  col+=vec3(.16,.105,.21)*edge;
  col*=.79+.21*smoothstep(.02,.62,y);
  if(part<.5&&rest.z>.28){
    vec2 q=vec2(rest.x,1.31-y)*338.;
    if(q.y< -11. && abs(q.x)>21.){
      q-=gaze*vec2(6.,4.);
      // Do not sample the grin through a compressed eyelid.
      q.y=min(-11.,(q.y+66.)/max(.105,1.-blink*.895)-66.);
    }
    vec2 local=q/vec2(512.,320.)+.5;
    if(max(abs(local.x-.5),abs(local.y-.5))<.49){
      vec2 origin=vec2(mod(expression,4.),floor(expression/4.));
      face=texture2D(atlas,(origin+local)/vec2(4.,2.),-.45);
      float aa=clamp(length(fwidth(q))*.021,.032,.42);
      face.a=smoothstep(.5-aa,.5+aa,face.a);
      float red=max(0.,face.r-face.b);
      face.rgb+=red*vec3(.065,.012,.0)+charge*red*vec3(.6,.35,.24);
    }
    glow=exp(-dot((p-vec2(.299,1.49))*vec2(5.,6.),(p-vec2(.299,1.49))*vec2(5.,6.)));
    col+=charge*glow*vec3(.52,.036,.129);
  }
  col+=charge*edge*vec3(.26,.12,.43);
  gl_FragColor=vec4(mix(col,face.rgb,face.a),1.);
  #else
  #ifdef PIKACHU
  vec3 base=vec3(255.,216.,40.)/255.;
  float yellow=1.;
  const vec3 chestnut=vec3(122.,70.,28.)/255.;
  if(part<.5){
    if(rest.z>.08&&y>1.09){
      // Measure the disc on the curved cheek, not a flat projection.
      vec2 cheek=vec2(atan(p.x,rest.z-.15)-.947,y-1.277);
      glow=spot(cheek,vec2(.287,.138));
      base=mix(base,vec3(230.,50.,41.)/255.,glow);
      yellow=1.-glow;
    }else if(rest.z<-.1){
      float stripe=max(spot(vec2(p.x,y-1.005+.094*p.x*p.x),vec2(.406,.075)),
                       spot(vec2(p.x,y-.707+.076*p.x*p.x),vec2(.421,.069)));
      base=mix(base,chestnut,stripe);
      yellow=1.-stripe;
    }
  }else if(part<1.5){
    float cap=band(t-.647-.037*cos(6.283185*st.x)+.022*sin(6.283185*st.x));
    base=mix(base,vec3(30.,28.,30.)/255.,cap);
    yellow=1.-cap;
  }else if(part>4.5){
    float tooth=1.-abs(2.*fract((clamp(st.x,.55,.765)-.568)/.052)-1.);
    float root=band(.41+tooth*.051-y);
    base=mix(base,chestnut,root);
    yellow=1.-root;
  }else if(part>2.5){
    float crease=band(.002-abs(abs(st.x)-.027))*smoothstep(.21,.31,t);
    base=mix(base,chestnut,crease*.45);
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
      // Compensate for the curvature away from the muzzle without
      // tying the eye centres to the changing depth of the cheek.
      float ax=abs(rest.x);
      float eyeX=mix(ax*369.,106.+(ax-.27)*410.+(y-1.478)*12.,smoothstep(.135,.171,ax));
      vec2 q=vec2(sign(rest.x)*eyeX,(1.381-y)*398.);
      const float eyeY=38.;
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
        #ifdef PIKACHU
        if(abs(q.x)<53.)bias=clamp((footprint-2.)*.029,0.,.162);
        #endif
        face.a=smoothstep(.5-aa,.5+aa,face.a+bias);
      }
  }
  vec3 n=normalize(N);
  #ifdef PIKACHU
  float light=dot(n,normalize(vec3(-.435,.745,.51)));
  // Rounded transitions between shadow, local colour and warm top light.
  vec3 shade=mix(base*vec3(.69,.52,.56),vec3(214.,152.,16.)/255.,yellow);
  float lit=smoothstep(-.485,.571,light);
  vec3 col=mix(shade,base,lit);
  float top=smoothstep(.24,1.,light);
  col=mix(col,vec3(1.,.948,.344),top*.4*yellow);
  col*=mix(vec3(.962,.932,.803),vec3(1.),smoothstep(.1,1.55,y));
  // Broad side fill, soft bounce from below and narrow warm terminator.
  col*=1.-vec3(.04,.092,.081)*smoothstep(.12,.89,n.x)*yellow;
  col+=vec3(.049,.067,.015)*smoothstep(.48,1.,-n.y)*yellow;
  col+=top*(1.-yellow)*vec3(.045,.031,.034);
  col+=glow*vec3(.041,.018,.02)*max(0.,dot(n,normalize(vec3(-.35,.48,.63))));
  float ao=0.;
  if(part<.5){
    float underChin=1.-smoothstep(.0,.19,abs(y-1.012));
    float insideLegs=1.-smoothstep(.045,.365,p.x);
    ao+=.11*underChin*smoothstep(.18,.45,rest.z);
    ao+=.48*max(contact(shoulderL,palmL),contact(shoulderR,palmR));
    ao+=.21*insideLegs*(1.-smoothstep(.161,.502,y));
    // Soft inward fold between the two rounded haunches.
    float legFold=abs(p.x-.133-.24*smoothstep(.26,.62,y));
    ao+=.14*(1.-smoothstep(.0,.134,legFold))*(1.-smoothstep(.24,.61,y))*smoothstep(.21,.465,rest.z);
  }else if(part<1.5){
    ao=.19*(1.-smoothstep(.14,.4,t));
  }else if(part<2.5){
    ao=.105*(1.-smoothstep(.12,.49,t))+.185*smoothstep(.67,.99,t);
  }else if(part<3.5){
    ao=.28*(1.-smoothstep(.06,.28,t));
  }
  col*=mix(vec3(1.),vec3(.745,.478,.27),clamp(ao,0.,1.));
  float edge=pow(clamp(1.-dot(n,normalize(viewDir)),0.,1.),3.);
  col+=vec3(.096,.105,.05)*edge*(.55+.45*lit);
  if(part>1.5 && part<2.5) col+=vec3(.068,.114,.044)*edge;
  #else
  float light=dot(n,normalize(vec3(-.45,.78,.55)));
  float lit=smoothstep(-.21,-.103,light);
  float high=smoothstep(.82,.895,light);
  vec3 shade=base*vec3(.87,.727,.575);

  vec3 col=mix(shade,base,lit);
  col=mix(col,vec3(1.,.955,.829),high*(.116+.19*base.r));
  float edge=pow(1.-max(0.,dot(n,normalize(viewDir))),3.);
  col=mix(col,vec3(1.,.887,.68),edge*.33);
  #endif
  col+=charge*(glow*vec3(.4,.38,.04)+edge*.23)*amber;
  gl_FragColor=vec4(mix(col,face.rgb,face.a),1.);
  #endif
}`;

export function toon(atlas: T.Texture, petId: PetId) {
  const uniforms = {
    crest: { value: 0 },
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
    defines:
      petId === "pikachu"
        ? { PIKACHU: 1, ARM_L: names.indexOf("arm_L"), ARM_R: names.indexOf("arm_R") }
        : petId === "gengar"
          ? { GENGAR: 1 }
          : {},
  });
  const viewport = new T.Vector2();
  const outline = new T.ShaderMaterial({
    vertexShader,
    defines:
      petId === "pikachu"
        ? { HULL: 1, PIKACHU: 1 }
        : petId === "gengar"
          ? { HULL: 1, GENGAR: 1 }
          : { HULL: 1 },
    uniforms: { crest: uniforms.crest, viewport: { value: viewport } },
    fragmentShader:
      petId === "gengar"
        ? "void main(){gl_FragColor=vec4(27./255.,15./255.,46./255.,1.);}"
        : "void main(){gl_FragColor=vec4(74./255.,43./255.,17./255.,1.);}",
    side: T.BackSide,
  });
  outline.onBeforeRender = (renderer) => {
    renderer.getSize(viewport);
  };
  return { fill, outline, uniforms };
}
