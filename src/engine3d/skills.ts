import * as T from "three";
import { duration } from "./thunderbolt";
import type { IPetRig } from "./types";

export const skillLabels = {
  thunderbolt: "十万伏特",
  quick_attack: "电光一闪",
  thunder_wave: "电磁波",
  shadow_ball: "暗影球",
  will_o_wisp: "鬼火",
  hypnosis_night_shade: "催眠术 · 黑夜魔影",
};
export type Skill = keyof typeof skillLabels;
export const skills = Object.keys(skillLabels) as Skill[];
export const primarySkill = (pet: string): Skill => (pet === "gengar" ? "shadow_ball" : "thunderbolt");
export const lifetime = (id: Skill) =>
  id === "hypnosis_night_shade" ? 2.8 : id === "will_o_wisp" ? 2.3 : duration;

// Single envelope per cast. Pattern motion is continuous, without a strobe.
// Coordinates are in half-viewport heights so rings stay circular on wide screens.
const common = `
varying vec2 tex;
uniform vec2 origin,target;
uniform float aspect,t,motion,power;
float hash(vec2 p){
  vec3 p3=fract(vec3(p.xyx)*.1031);
  p3+=dot(p3,p3.yzx+33.33);
  return fract((p3.x+p3.y)*p3.z);
}
float noise(vec2 p){
  vec2 a=floor(p),b=fract(p);
  b=b*b*(3.-2.*b);
  return mix(mix(hash(a),hash(a+vec2(1.,0.)),b.x),
    mix(hash(a+vec2(0.,1.)),hash(a+1.),b.x),b.y);
}
float fbm(vec2 p){
  return .56*noise(p)+.28*noise(2.07*p+3.)+.16*noise(4.1*p-7.);
}
float halo(float d,float width){float s=d/width;return 1./(1.+s*s);}
float line(float d,float width){return 1.-smoothstep(width*.4,width,abs(d));}
vec2 polar(float a){return vec2(cos(a),sin(a));}
vec2 screen(){return (tex*2.-1.)*vec2(aspect,1.);}
const vec3 violet=vec3(.49,.14,.96),ice=vec3(.59,.96,1.),gold=vec3(1.,.76,.08);
`;
const fragments = {
  quick_attack: `
    uniform sampler2D silhouette;
    uniform vec2 trail;
    void main(){
      vec2 p=screen()-origin;
      float shade=0.;
      vec2 stepUV=trail/vec2(aspect,1.)*.5;
      for(int i=1;i<=4;i++){
        vec2 uv=tex+float(i)*stepUV;
        if(all(greaterThan(uv,vec2(0.)))&&all(lessThan(uv,vec2(1.))))
          shade+=texture2D(silhouette,uv).a*(1.-float(i)*.18);
      }
      shade=min(1.,shade*.47)*(1.-texture2D(silhouette,tex).a);
      float sparks=0.;
      for(int i=0;i<16;i++){
        float j=float(i),age=clamp((t-.31-j*.023)*1.62,0.,1.);
        vec2 q=p+trail*(j*.33)-vec2(.18*sin(j*9.),-.28+age*(.47+.24*sin(j))-.38*age*age);
        q/=1.-age+.01;
        sparks+=i%3==0?halo(length(q),.051):line(abs(q.x*q.y),.00055)*line(length(q),.089);
      }
      gl_FragColor=vec4(mix(gold,vec3(1.,.99,.69),min(sparks,1.)),power*min(1.,shade+sparks));
    }`,
  thunder_wave: `
    void main(){
      vec2 p=screen()-target;
      float r=length(p),wave=0.,arc=0.;
      float n=noise(p*15.+motion*t)*.052+noise(p*42.-motion*t)*.021;
      for(int i=0;i<3;i++){
        float d=r-(.13+t*(.36+.19*motion)+float(i)*.22)+n*motion;
        wave+=halo(d,.016)+.29*halo(d,.06);
      }
      float a=atan(p.y,p.x);
      float d=r-.33-(noise(p*27.+motion*t)-.5)*.21*motion;
      arc=halo(d,.012)*smoothstep(.08,.39,cos(a*7.+motion*t));
      gl_FragColor=vec4(mix(ice,gold,clamp(arc+.5+.5*cos(14.*r-t*6.),0.,1.)),power*min(1.,wave+arc));
    }`,
  will_o_wisp: `
    void main(){
      vec2 p=screen()-target;
      float flame=0.,mist=0.;
      for(int i=0;i<4;i++){
        float a=float(i)*1.570796+t*2.32*motion;
        vec2 orbit=vec2(.59,.385);
        vec2 q=p-orbit*polar(a);
        for(int j=1;j<=6;j++){
          float k=float(j);
          mist+=halo(length(p-orbit*polar(a-.129*k*motion)),.066)*(.42-.056*k);
        }
        float falloff=1.-smoothstep(.22,.43,length(q));
        if(falloff>0.){
          float f=fbm(q*9.-vec2(0.,t*2.2*motion));
          q.x+=(f-.5)*(.09+max(0.,q.y)*.83);
          q.y-=f*.076;
          float d=length(q*vec2(1.,q.y>0.?.45:1.))+.12*max(0.,q.y)-.073*f;
          flame+=falloff*(line(d,.099)+.57*halo(d,.14));
          mist+=falloff*halo(length(q),.187)*.52;
        }
      }
      vec3 col=mix(violet,vec3(.14,.39,1.),min(1.,flame));
      gl_FragColor=vec4(mix(col,ice,smoothstep(.62,1.5,flame)),power*min(1.,flame+mist));
    }`,
  shadow_ball: `
    void main(){
      float launch=smoothstep(.64,.98,t),hit=smoothstep(.94,1.51,t);
      vec2 p=screen()-mix(origin,target,launch);
      float radius=.073+.16*smoothstep(.0,.48,t)-.071*smoothstep(.48,.64,t)+.085*launch;
      float r=length(p),angle=atan(p.y,p.x);
      float swirl=.5+.5*sin(angle*3.+r*32.-t*9.*motion+2.*noise(p*19.));
      float shell=r-radius+.019*swirl;
      float edge=halo(shell,.023);
      vec3 col=mix(vec3(.042,.009,.097),violet,swirl*.47+edge*.49);
      col+=edge*vec3(.52,.44,.94);
      float alpha=min(1.,1.-smoothstep(-.013,.015,shell)+.54*halo(shell,.061)+edge);
      float burst=smoothstep(.935,1.02,t);
      float ring=halo(r-.21-hit*(.42+.32*motion),.025);
      float debris=0.;
      for(int i=0;i<21;i++){
        float k=float(i);
        vec2 q=p-polar(k*2.4)*(.21+hit*(.38+.31*sin(k*17.))*motion);
        debris+=line(abs(q.x)+abs(q.y),.042+.019*cos(k));
      }
      col=mix(col,mix(vec3(.13,.02,.27),violet,ring),burst);
      gl_FragColor=vec4(col,power*mix(alpha,min(1.,ring+debris),burst));
    }`,
  hypnosis_night_shade: `
    void main(){
      vec2 p=screen();
      float f=fbm(p*3.+motion*t*.37);
      float rim=smoothstep(.46,1.38,length(tex*2.-1.)+f*.28);
      float ripple=.5+.5*cos(24.*length(p)-t*4.*motion+f*1.4);
      vec3 col=mix(vec3(.087,.022,.19),violet,.19*f+.32*ripple);
      gl_FragColor=vec4(col,power*(.62*rim+.21*ripple*ripple+.085));
    }`,
};

type Effect = keyof typeof fragments;
const smooth = T.MathUtils.smoothstep;
export class SkillField {
  private readonly uniforms = {
    origin: { value: new T.Vector2() },
    target: { value: new T.Vector2() },
    aspect: { value: 1 },
    t: { value: 0 },
    motion: { value: 1 },
    power: { value: 0 },
    trail: { value: new T.Vector2() },
    silhouette: { value: null as T.FramebufferTexture | null },
  };
  readonly mesh: T.Mesh<T.PlaneGeometry, T.ShaderMaterial>;
  private disposed = false;
  private aim = new T.Vector2();
  private delta = new T.Vector3();
  constructor(readonly id: Effect) {
    const material = new T.ShaderMaterial({
      uniforms: this.uniforms,
      vertexShader: "varying vec2 tex;void main(){tex=uv;gl_Position=vec4(position.xy,0.,1.);}",
      fragmentShader: common + fragments[id],
      depthTest: false,
      depthWrite: false,
      transparent: true,
    });
    this.mesh = new T.Mesh(new T.PlaneGeometry(2, 2), material);
    this.mesh.frustumCulled = false;
    this.mesh.renderOrder = 10;
    if (id === "quick_attack") {
      // Reuse the submitted skinned silhouette for all four echoes. No second
      // character draw or CPU readback, even with a replacement GLB.
      this.mesh.onBeforeRender = (renderer) => {
        const { width, height } = renderer.domElement;
        const slot = this.uniforms.silhouette;
        if (slot.value?.image.width !== width || slot.value.image.height !== height) {
          slot.value?.dispose();
          slot.value = new T.FramebufferTexture(width, height);
        }
        renderer.copyFramebufferToTexture(slot.value);
      };
    }
  }
  update(rig: IPetRig, camera: T.PerspectiveCamera, t: number, reduced: boolean, cursor: T.Vector2) {
    const u = this.uniforms;
    const duration = lifetime(this.id);
    this.mesh.visible = !this.disposed && t >= 0 && t < duration;
    if (!this.mesh.visible) return;
    camera.updateMatrixWorld();
    const motion = reduced ? 0.29 : 1;
    u.motion.value = motion;
    u.aspect.value = camera.aspect;
    u.t.value = t;
    u.power.value = smooth(t, 0, 0.29) * (1 - smooth(t, duration * 0.75, duration)) * (reduced ? 0.44 : 1);
    const center = new T.Vector3();
    rig.getSocketWorldPosition("core", center);
    if (this.id === "shadow_ball") {
      const mouth = new T.Vector3();
      if (rig.getSocketWorldPosition("mouth", mouth)) center.copy(mouth).add(new T.Vector3(0, -0.36, 0.09));
    }
    center.project(camera);
    u.origin.value.set(center.x * camera.aspect, center.y);
    if (this.id === "quick_attack" || this.id === "shadow_ball") {
      if (t < 0.25 || !this.aim.lengthSq()) {
        this.aim.copy(cursor);
        if (this.aim.length() < 0.25) this.aim.set(0.73, 0.26);
      }
      u.target.value.copy(this.aim);
    } else u.target.value.copy(cursor);
    u.target.value.x *= camera.aspect;
    if (this.id === "quick_attack" || this.id === "shadow_ball") u.target.value.multiplyScalar(0.77);
    if (this.id === "shadow_ball" && reduced) u.target.value.lerp(u.origin.value, 0.64);
    if (this.id === "quick_attack") {
      const end = u.target.value.clone().sub(u.origin.value).clampLength(0, 0.64);
      end.x = T.MathUtils.clamp(end.x, -0.39 * camera.aspect, 0.39 * camera.aspect);
      end.y = T.MathUtils.clamp(end.y, -0.26, 0.26);
      end.multiplyScalar(motion);
      const k = smooth(t, 0.27, 0.85) * (1 - smooth(t, 0.92, duration));
      const control = end.clone().multiplyScalar(0.5);
      control.y += 0.15 * motion;
      const offset = new T.QuadraticBezierCurve(new T.Vector2(), control, end).getPoint(k);
      const span =
        (camera.position.distanceTo(rig.root.position) * Math.tan((camera.fov * Math.PI) / 360)) /
        camera.zoom;
      this.delta.set(offset.x * span, offset.y * span, 0).applyQuaternion(camera.quaternion);
      rig.root.position.add(this.delta);
      rig.root.updateMatrixWorld();
      u.origin.value.add(offset);
      u.trail.value.copy(end).multiplyScalar(0.39 * k);
    }
  }
  restore(rig: IPetRig) {
    if (!this.delta.lengthSq()) return;
    rig.root.position.sub(this.delta);
    rig.root.updateMatrixWorld();
    this.delta.setScalar(0);
  }
  dispose() {
    if (this.disposed) return;
    this.disposed = true;
    this.mesh.removeFromParent();
    this.mesh.geometry.dispose();
    this.mesh.material.dispose();
    this.uniforms.silhouette.value?.dispose();
  }
}
