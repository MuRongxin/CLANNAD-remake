// The guide follows the reference's original coordinates and proportions.
fn mouse_cubic_point(curve:mat4x2<f32>,t:f32) -> vec2<f32> {
    let u=1.0-t;
    return u*u*u*curve[0]+3.0*u*u*t*curve[1]+3.0*u*t*t*curve[2]+t*t*t*curve[3];
}
fn mouse_curve_distance(p:vec2<f32>,curve:mat4x2<f32>) -> vec2<f32> {
    var previous=curve[0];
    var nearest=1e10;
    var crossings=0.0;
    for(var step=1u;step<=16u;step=step+1u){
        let point=mouse_cubic_point(curve,f32(step)/16.0);
        let edge=point-previous;
        let v=p-previous;
        let offset=v-edge*clamp(dot(v,edge)/max(dot(edge,edge),0.0001),0.0,1.0);
        nearest=min(nearest,dot(offset,offset));
        if((previous.y>p.y)!=(point.y>p.y)){
            if(p.x<previous.x+(point.x-previous.x)*(p.y-previous.y)/(point.y-previous.y)){
                crossings=crossings+1.0;
            }
        }
        previous=point;
    }
    return vec2<f32>(nearest,crossings);
}
fn mouse_shell(uv:vec2<f32>,size:vec2<f32>,part:f32,selection_tint:vec4<f32>,stroke:f32) -> vec4<f32> {
    let p=vec2<f32>(131.0,187.0)+uv*vec2<f32>(149.0,218.0);
    var curves=array<mat4x2<f32>,6>(
        mat4x2<f32>(vec2<f32>(205.0,189.0),vec2<f32>(167.0,189.0),vec2<f32>(140.0,194.0),vec2<f32>(139.0,234.0)),
        mat4x2<f32>(vec2<f32>(139.0,234.0),vec2<f32>(138.0,263.0),vec2<f32>(129.0,297.0),vec2<f32>(135.0,336.0)),
        mat4x2<f32>(vec2<f32>(135.0,336.0),vec2<f32>(141.0,382.0),vec2<f32>(165.0,402.0),vec2<f32>(204.0,403.0)),
        mat4x2<f32>(vec2<f32>(204.0,403.0),vec2<f32>(244.0,404.0),vec2<f32>(268.0,381.0),vec2<f32>(275.0,337.0)),
        mat4x2<f32>(vec2<f32>(275.0,337.0),vec2<f32>(281.0,301.0),vec2<f32>(269.0,263.0),vec2<f32>(268.0,234.0)),
        mat4x2<f32>(vec2<f32>(268.0,234.0),vec2<f32>(268.0,196.0),vec2<f32>(244.0,189.0),vec2<f32>(205.0,189.0)));
    var nearest=1e10;
    var crossings=0.0;
    for(var i=0u;i<6u;i=i+1u){
        let hit=mouse_curve_distance(p,curves[i]);
        nearest=min(nearest,hit.x);
        crossings=crossings+hit.y;
    }
    let inside=u32(crossings)%2u==1u;
    let distance=select(1.0,-1.0,inside)*sqrt(nearest)*0.7;
    let aa=max(0.55*104.3/size.x,0.4);
    let coverage=1.0-smoothstep(-aa,aa,distance);
    let outline=1.0-smoothstep(stroke-aa,stroke+aa,-distance);
    let selected=(part==6.0 && p.x<205.0)||(part==7.0 && p.x>205.0);
    let fill=select(0.0,1.0,selected)*(1.0-smoothstep(265.0,295.0,p.y));
    let line_alpha=outline*0.85;
    let alpha=line_alpha+fill*(1.0-line_alpha);
    let ink=vec3<f32>(0.0176420,0.0703601,0.0512695);
    let rgb=(ink*line_alpha+selection_tint.rgb*fill*(1.0-line_alpha))/max(alpha,0.001);
    return vec4<f32>(rgb,alpha*coverage*selection_tint.a);
}
