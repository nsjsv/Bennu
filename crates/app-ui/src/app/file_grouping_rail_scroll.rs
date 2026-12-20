//! 分组索引栏的滚动定位:组序 → 组头顶点偏移 → 滚动目标偏移,并把
//! 目标主动回写视口状态。编程 `scroll_to` 之后滚动区要到下一次事件才报告位置——只发
//! 命令的话,滚动条缓存与"当前组高亮"先停在原地;因此滚动命令必须与
//! `ListScrolled`/`IconGridScrolled` 同款的状态写入成对出现。定位数据
//! 与渲染同源:列表取合并行流、网格取根面板 flow,不重算分组。

use super::FileBrowser;

impl FileBrowser {

}

#[cfg(test)]
mod tests {
    

    

    
    
    
    
    
    
    
    

}
